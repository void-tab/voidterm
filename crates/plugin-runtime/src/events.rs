//! The host event source backed by the automation bus.
//!
//! The application owns one [`auto::EventBus`]. A plugin subscribes to the event kinds its
//! manifest declared; every matching event is delivered to the plugin as an `event/<kind>`
//! notification. Delivery runs on its own thread so a slow plugin cannot hold up the bus.

use std::{sync::Arc, thread, time::Duration};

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
}

impl BusEvents {
    /// An event source over the given bus.
    pub fn new(bus: EventBus) -> Self {
        Self { bus }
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
        let mut event_filter = EventFilter::all();
        for kind in kinds {
            let kind: EventKind = serde_json::from_value(Value::String(kind.clone()))
                .map_err(|_| format!("unknown event `{kind}`"))?;
            event_filter = event_filter.with_kind(kind);
        }
        if let Some(pattern) = filter {
            event_filter = event_filter
                .with_line_regex(pattern)
                .map_err(|error| format!("invalid event filter: {error}"))?;
        }

        let subscription = self.bus.subscribe(event_filter);
        let id = subscription.id();
        let notify = Arc::new(notify);
        let plugin = plugin.clone();
        thread::Builder::new()
            .name(format!("plugin-events-{id}"))
            .spawn(move || {
                while let Ok(event) = subscription.recv_timeout(POLL) {
                    let method = format!("event/{}", event.kind().as_str());
                    let payload = serde_json::to_value(&event).unwrap_or(Value::Null);
                    notify(&plugin, &method, payload);
                }
            })
            .map_err(|error| format!("could not start the delivery thread: {error}"))?;
        Ok(id)
    }

    fn unsubscribe(&self, _plugin: &PluginId, id: u64) {
        self.bus.unsubscribe(id);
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
