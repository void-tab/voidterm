//! Typed automation events and the in-process event bus.
//!
//! This crate has no dependency on the terminal, UI, network, or plugin crates. It owns the
//! typed events ([`event`]) and the in-process fan-out ([`bus`]) that the UI and the plugin
//! host consume. The catalog lives in [`event`]; the plugin-visible subset is the event
//! kinds a plugin declares in its manifest.
//!
//! The bus is non-blocking for publishers. Each [`Subscription`] has its own bounded queue for
//! high-volume terminal output lines, which are dropped oldest-first when the consumer falls
//! behind, and an unbounded queue for lifecycle events that must never be lost.

#![deny(unsafe_code)]

pub mod bus;
pub mod event;

pub use bus::{
    DEFAULT_OUTPUT_CAPACITY, EventBus, EventFilter, PublishReport, RecvTimeoutError, Subscription,
    TryRecvError,
};
pub use event::{Event, EventKind};

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn line(session: &str, seq: u64) -> Event {
        Event::TerminalOutputLine {
            session: session.to_string(),
            line: format!("line {seq}"),
            seq,
        }
    }

    #[test]
    fn filter_matches_kind_session_and_regex() {
        let filter = EventFilter::kinds([EventKind::TerminalOutputLine])
            .with_session("s1")
            .with_line_regex(r"^uid=")
            .unwrap();

        assert!(filter.matches(&Event::TerminalOutputLine {
            session: "s1".into(),
            line: "uid=0(root)".into(),
            seq: 1,
        }));
        assert!(!filter.matches(&Event::TerminalOutputLine {
            session: "s1".into(),
            line: "hostname".into(),
            seq: 2,
        }));
        assert!(!filter.matches(&Event::TerminalOutputLine {
            session: "s2".into(),
            line: "uid=0(root)".into(),
            seq: 3,
        }));
        assert!(!filter.matches(&Event::SessionCreated {
            session: "s1".into(),
            kind: "pty".into(),
            cwd: "/".into(),
        }));

        // A session filter excludes events that carry no session at all.
        let session_only = EventFilter::all().with_session("s1");
        assert!(!session_only.matches(&Event::ProjectClosed));

        // An unrestricted kind set still works, and a line regex rejects non-line events.
        let lifecycle = EventFilter::kinds([EventKind::ProjectClosed]);
        assert!(lifecycle.matches(&Event::ProjectClosed));
        let regex_only = EventFilter::all().with_line_regex("uid").unwrap();
        assert!(!regex_only.matches(&Event::ProjectClosed));
    }

    #[test]
    fn lifecycle_events_are_never_dropped() {
        let bus = EventBus::with_output_capacity(1);
        let subscription = bus.subscribe(EventFilter::all());

        for i in 0..256u64 {
            let report = bus.publish(Event::ToolInstalled {
                tool: format!("tool-{i}"),
                path: format!("/bin/tool-{i}"),
            });
            assert_eq!(report.subscribers, 1);
            assert_eq!(report.delivered, 1);
            assert_eq!(report.dropped, 0);
        }

        assert_eq!(subscription.dropped(), 0);
        for i in 0..256u64 {
            match subscription.try_recv().unwrap() {
                Event::ToolInstalled { tool, .. } => assert_eq!(tool, format!("tool-{i}")),
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert_eq!(subscription.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn output_lines_drop_oldest_for_slow_subscriber() {
        let bus = EventBus::with_output_capacity(3);
        let subscription = bus.subscribe(EventFilter::kinds([EventKind::TerminalOutputLine]));

        for seq in 1..=5 {
            bus.publish(line("s", seq));
        }

        assert_eq!(subscription.dropped(), 2);
        for seq in 3..=5 {
            assert_eq!(subscription.try_recv().unwrap(), line("s", seq));
        }
        assert_eq!(subscription.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn unsubscribe_stops_delivery_after_draining() {
        let bus = EventBus::new();
        let subscription = bus.subscribe(EventFilter::all());

        bus.publish(Event::ProjectClosed);
        assert_eq!(bus.subscriber_count(), 1);
        assert!(bus.unsubscribe(subscription.id()));
        assert!(!bus.unsubscribe(subscription.id()));
        assert_eq!(bus.subscriber_count(), 0);

        // Events accepted before unsubscribe remain readable; delivery is then closed.
        bus.publish(Event::ProjectClosed);
        assert_eq!(subscription.try_recv().unwrap(), Event::ProjectClosed);
        assert_eq!(subscription.try_recv(), Err(TryRecvError::Disconnected));
    }

    #[test]
    fn subscribers_do_not_interfere() {
        let bus = EventBus::with_output_capacity(1);
        let a = bus.subscribe(EventFilter::all().with_session("a"));
        let b = bus.subscribe(EventFilter::all().with_session("b"));
        let lines = bus.subscribe(EventFilter::kinds([EventKind::TerminalOutputLine]));

        for seq in 1..=10 {
            bus.publish(line("a", seq));
            bus.publish(line("b", seq));
        }

        assert_eq!(a.dropped(), 9);
        assert_eq!(b.dropped(), 9);
        assert_eq!(lines.dropped(), 19);

        assert_eq!(a.try_recv().unwrap(), line("a", 10));
        assert_eq!(b.try_recv().unwrap(), line("b", 10));
        assert_eq!(lines.try_recv().unwrap(), line("b", 10));
        assert_eq!(a.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(b.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(lines.try_recv(), Err(TryRecvError::Empty));

        bus.publish(Event::SessionClosed {
            session: "a".into(),
            reason: "exit".into(),
        });
        assert_eq!(
            a.try_recv().unwrap(),
            Event::SessionClosed {
                session: "a".into(),
                reason: "exit".into(),
            }
        );
        assert_eq!(b.try_recv(), Err(TryRecvError::Empty));
        assert_eq!(lines.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn recv_timeout_reports_timeout_and_delivers_queued_events() {
        let bus = EventBus::new();
        let subscription = bus.subscribe(EventFilter::all());

        assert_eq!(
            subscription.recv_timeout(Duration::ZERO),
            Err(RecvTimeoutError::Timeout)
        );

        bus.publish(Event::ProjectClosed);
        assert_eq!(
            subscription
                .recv_timeout(Duration::from_millis(50))
                .unwrap(),
            Event::ProjectClosed
        );
    }
}
