//! The host event source backed by the automation bus.
//!
//! The application owns one [`auto::EventBus`]. A plugin subscribes to the event kinds its
//! manifest declared; every matching event is delivered to the plugin as an `event/<kind>`
//! notification. Delivery runs on its own thread so a slow plugin cannot hold up the bus.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use auto::{Event, EventBus, EventFilter, EventKind};
use crossbeam_channel::Receiver;
use net::transfer::{TransferDirection, TransferEvent};
use plugin::PluginId;
use plugin_host::HostEvents;
use serde_json::Value;

/// How long a delivery thread waits before it checks whether the subscription is still live.
const POLL: Duration = Duration::from_millis(200);

/// The event source the plugin host subscribes through.
pub struct BusEvents {
    bus: EventBus,
    /// Subscription id -> owning plugin, so a plugin can only cancel its own.
    owners: Mutex<HashMap<u64, PluginId>>,
}

impl BusEvents {
    /// An event source over the given bus.
    pub fn new(bus: EventBus) -> Self {
        Self {
            bus,
            owners: Mutex::new(HashMap::new()),
        }
    }

    /// The bus this source publishes into.
    pub fn bus(&self) -> &EventBus {
        &self.bus
    }
}

impl HostEvents for BusEvents {
    fn subscribe(
        &self,
        plugin: &PluginId,
        kinds: &[String],
        filter: Option<&str>,
        notify: plugin_host::EventNotifier,
    ) -> Result<u64, String> {
        if kinds.is_empty() {
            return Err("a subscription needs at least one event kind".to_owned());
        }
        let mut parsed_kinds = Vec::with_capacity(kinds.len());
        for kind in kinds {
            let kind: EventKind = serde_json::from_value(Value::String(kind.clone()))
                .map_err(|_| format!("unknown event `{kind}`"))?;
            parsed_kinds.push(kind);
        }
        let mut event_filter = EventFilter::kinds(parsed_kinds);
        if let Some(pattern) = filter {
            event_filter = event_filter
                .with_line_regex(pattern)
                .map_err(|error| format!("invalid event filter: {error}"))?;
        }

        let subscription = self.bus.subscribe(event_filter);
        let id = subscription.id();
        self.owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(id, plugin.clone());
        let notify = Arc::new(notify);
        let plugin = plugin.clone();
        if let Err(error) = thread::Builder::new()
            .name(format!("plugin-events-{id}"))
            .spawn(move || {
                while let Ok(event) = subscription.recv_timeout(POLL) {
                    let method = format!("event/{}", event.kind().as_str());
                    let payload = serde_json::to_value(&event).unwrap_or(Value::Null);
                    notify(&plugin, &method, payload);
                }
            })
        {
            self.owners
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&id);
            self.bus.unsubscribe(id);
            return Err(format!("could not start the delivery thread: {error}"));
        }
        Ok(id)
    }

    fn unsubscribe(&self, plugin: &PluginId, id: u64) -> Result<(), String> {
        let mut owners = self
            .owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match owners.get(&id) {
            Some(owner) if owner == plugin => {
                owners.remove(&id);
                drop(owners);
                self.bus.unsubscribe(id);
                Ok(())
            }
            Some(_) => Err("the subscription belongs to another plugin".to_owned()),
            None => Err("unknown subscription".to_owned()),
        }
    }
}

/// Forward the progress of the file transfers into the automation bus.
pub fn spawn_transfer_bridge(
    receiver: Receiver<TransferEvent>,
    bus: EventBus,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("plugin-runtime-transfer-events".to_owned())
        .spawn(move || {
            while let Ok(event) = receiver.recv() {
                let published = match event {
                    TransferEvent::Progress {
                        transfer,
                        direction,
                        bytes,
                        total,
                    } => Event::TransferProgress {
                        transfer: transfer.to_string(),
                        direction: match direction {
                            TransferDirection::Upload => "upload".to_owned(),
                            TransferDirection::Download => "download".to_owned(),
                        },
                        bytes,
                        total,
                    },
                    TransferEvent::Completed {
                        transfer,
                        path,
                        sha256,
                    } => Event::TransferCompleted {
                        transfer: transfer.to_string(),
                        path,
                        sha256,
                    },
                    TransferEvent::Failed { transfer, error } => Event::TransferFailed {
                        transfer: transfer.to_string(),
                        error,
                    },
                };
                bus.publish(published);
            }
        })
        .expect("spawn the transfer event bridge")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(name: &str) -> PluginId {
        PluginId::new(name).expect("plugin id")
    }

    #[test]
    fn empty_subscriptions_are_rejected_and_unsubscribe_is_owner_scoped() {
        let bus = EventBus::new();
        let events = BusEvents::new(bus);
        let alpha = plugin("dev.test.alpha");
        let beta = plugin("dev.test.beta");
        let notifier = Box::new(|_: &PluginId, _: &str, _: Value| {});

        assert!(events.subscribe(&alpha, &[], None, notifier).is_err());
        let id = events
            .subscribe(
                &alpha,
                &["project.opened".to_owned()],
                None,
                Box::new(|_: &PluginId, _: &str, _: Value| {}),
            )
            .expect("valid subscription");
        assert!(events.unsubscribe(&beta, id).is_err());
        assert!(events.unsubscribe(&alpha, id).is_ok());
        assert!(events.unsubscribe(&alpha, id).is_err());
    }
}
