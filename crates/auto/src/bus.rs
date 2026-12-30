//! In-process typed event bus with per-subscriber backpressure.
//!
//! Publishing never blocks the caller: each subscription owns a queue guarded by a short mutex,
//! and only lifecycle events are guaranteed delivery. High-volume terminal output lines use a
//! bounded drop-oldest queue so a slow recipe, plugin, or UI consumer cannot stall the UI thread.
//!
//! Lifecycle events are queued without a bound because dropping them would corrupt automation
//! state (for example, a missed `session.created` would strand a recipe run). A subscriber that
//! never drains lifecycle events is already broken; the bus prefers that failure mode over
//! silently losing state.
//!
//! Ordering is preserved within each queue. Lifecycle events are dequeued before high-volume
//! lines, so a burst of output cannot delay a close event behind the backlog it caused.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
pub use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::event::{Event, EventKind};

/// Default per-subscriber capacity for droppable high-volume events.
pub const DEFAULT_OUTPUT_CAPACITY: usize = 1024;

/// Predicate applied to every published event before it reaches a subscriber.
///
/// `None` for a dimension means "no constraint". A session filter only matches events that carry
/// a session id; a line regex only matches [`Event::TerminalOutputLine`] events, because it is a
/// constraint on terminal text rather than on metadata.
#[derive(Clone, Debug, Default)]
pub struct EventFilter {
    kinds: Option<HashSet<EventKind>>,
    session: Option<String>,
    line_regex: Option<Regex>,
}

impl EventFilter {
    /// A filter that matches every event.
    pub fn all() -> Self {
        Self::default()
    }

    /// A filter restricted to the given event kinds.
    pub fn kinds<I>(kinds: I) -> Self
    where
        I: IntoIterator<Item = EventKind>,
    {
        Self {
            kinds: Some(kinds.into_iter().collect()),
            ..Self::default()
        }
    }

    /// Add one event kind to the allowed set.
    pub fn with_kind(mut self, kind: EventKind) -> Self {
        self.kinds.get_or_insert_with(HashSet::new).insert(kind);
        self
    }

    /// Add several event kinds to the allowed set.
    pub fn with_kinds<I>(mut self, kinds: I) -> Self
    where
        I: IntoIterator<Item = EventKind>,
    {
        self.kinds.get_or_insert_with(HashSet::new).extend(kinds);
        self
    }

    /// Restrict delivery to events for one session.
    pub fn with_session(mut self, session: impl Into<String>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// Restrict output lines to those matching `pattern`.
    pub fn with_line_regex(mut self, pattern: &str) -> Result<Self, regex::Error> {
        self.line_regex = Some(Regex::new(pattern)?);
        Ok(self)
    }

    /// Restrict output lines to those matching an already compiled regex.
    pub fn with_compiled_line_regex(mut self, regex: Regex) -> Self {
        self.line_regex = Some(regex);
        self
    }

    /// Whether `event` passes every constraint in this filter.
    pub fn matches(&self, event: &Event) -> bool {
        if let Some(kinds) = &self.kinds
            && !kinds.contains(&event.kind())
        {
            return false;
        }

        if let Some(session) = &self.session
            && event.session() != Some(session.as_str())
        {
            return false;
        }

        if let Some(regex) = &self.line_regex {
            match event.line() {
                Some(line) if regex.is_match(line) => {}
                _ => return false,
            }
        }

        true
    }

    /// The allowed kind set, if one was configured.
    pub fn kind_set(&self) -> Option<&HashSet<EventKind>> {
        self.kinds.as_ref()
    }

    /// The session id constraint, if one was configured.
    pub fn session_id(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// The line regex constraint, if one was configured.
    pub fn line_regex(&self) -> Option<&Regex> {
        self.line_regex.as_ref()
    }
}

/// Summary of one [`EventBus::publish`] call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PublishReport {
    /// Subscriptions whose filter matched the event.
    pub subscribers: usize,
    /// Subscriptions that accepted the event into a queue.
    pub delivered: usize,
    /// High-volume events dropped by this publish to make room (oldest first).
    pub dropped: u64,
}

/// A shared, cheap-to-clone handle to the bus.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<BusInner>,
}

struct BusInner {
    next_id: AtomicU64,
    output_capacity: usize,
    subscribers: RwLock<HashMap<u64, Arc<Subscriber>>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    /// Create a bus with [`DEFAULT_OUTPUT_CAPACITY`].
    pub fn new() -> Self {
        Self::with_output_capacity(DEFAULT_OUTPUT_CAPACITY)
    }

    /// Create a bus whose per-subscriber high-volume queue holds at most `output_capacity`
    /// events. Values below one are raised to one; zero would silently discard every line.
    pub fn with_output_capacity(output_capacity: usize) -> Self {
        Self {
            inner: Arc::new(BusInner {
                next_id: AtomicU64::new(1),
                output_capacity: output_capacity.max(1),
                subscribers: RwLock::new(HashMap::new()),
            }),
        }
    }

    /// The configured per-subscriber high-volume queue capacity.
    pub fn output_capacity(&self) -> usize {
        self.inner.output_capacity
    }

    /// Register a filter and return its single-consumer subscription.
    pub fn subscribe(&self, filter: EventFilter) -> Subscription {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let subscriber = Arc::new(Subscriber {
            filter,
            capacity: self.inner.output_capacity,
            state: Mutex::new(QueueState::default()),
            ready: Condvar::new(),
            dropped: AtomicU64::new(0),
        });

        let mut subscribers = self
            .inner
            .subscribers
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.insert(id, Arc::clone(&subscriber));

        Subscription { id, subscriber }
    }

    /// Remove a subscription. Queued events already accepted remain readable until drained, then
    /// the subscription reports [`TryRecvError::Disconnected`]. Returns whether `id` was live.
    pub fn unsubscribe(&self, id: u64) -> bool {
        let removed = {
            let mut subscribers = self
                .inner
                .subscribers
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            subscribers.remove(&id)
        };

        match removed {
            Some(subscriber) => {
                subscriber.close();
                true
            }
            None => false,
        }
    }

    /// Number of live subscriptions.
    pub fn subscriber_count(&self) -> usize {
        self.inner
            .subscribers
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Deliver `event` to every matching subscription without blocking.
    ///
    /// High-volume events are dropped oldest-first for a subscription whose output queue is full;
    /// lifecycle events are always enqueued.
    pub fn publish(&self, event: Event) -> PublishReport {
        let mut report = PublishReport::default();
        let subscribers = self
            .inner
            .subscribers
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        for subscriber in subscribers.values() {
            if !subscriber.filter.matches(&event) {
                continue;
            }
            report.subscribers += 1;
            match subscriber.try_deliver(event.clone()) {
                Delivery::Delivered { dropped } => {
                    report.delivered += 1;
                    report.dropped += dropped;
                }
                Delivery::Closed => {}
            }
        }

        report
    }
}

/// A single-consumer view of one subscription. Deliberately not `Clone`: two consumers on one
/// queue would race and silently steal events from each other.
pub struct Subscription {
    id: u64,
    subscriber: Arc<Subscriber>,
}

impl Subscription {
    /// The stable subscription id accepted by [`EventBus::unsubscribe`].
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Total high-volume events dropped for this subscription since it was created.
    pub fn dropped(&self) -> u64 {
        self.subscriber.dropped.load(Ordering::Relaxed)
    }

    /// Pop the next event without blocking.
    pub fn try_recv(&self) -> Result<Event, TryRecvError> {
        let mut state = self.subscriber.lock();
        match state.pop() {
            Some(event) => Ok(event),
            None if state.closed => Err(TryRecvError::Disconnected),
            None => Err(TryRecvError::Empty),
        }
    }

    /// Pop the next event, waiting at most `timeout` for one to arrive.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Event, RecvTimeoutError> {
        let start = Instant::now();
        loop {
            let mut state = self.subscriber.lock();
            match state.pop() {
                Some(event) => return Ok(event),
                None if state.closed => return Err(RecvTimeoutError::Disconnected),
                None => {}
            }

            let elapsed = start.elapsed();
            if elapsed >= timeout {
                return Err(RecvTimeoutError::Timeout);
            }

            let _ = self
                .subscriber
                .ready
                .wait_timeout(state, timeout - elapsed)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    /// Whether the subscription currently has no queued events.
    pub fn is_empty(&self) -> bool {
        self.subscriber.lock().is_empty()
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("id", &self.id)
            .field("dropped", &self.dropped())
            .finish()
    }
}

struct Subscriber {
    filter: EventFilter,
    capacity: usize,
    state: Mutex<QueueState>,
    ready: Condvar,
    dropped: AtomicU64,
}

impl Subscriber {
    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn try_deliver(&self, event: Event) -> Delivery {
        let mut state = self.lock();
        if state.closed {
            return Delivery::Closed;
        }

        let dropped = if event.is_high_volume() {
            let mut dropped = 0;
            if state.output.len() >= self.capacity {
                state.output.pop_front();
                dropped = 1;
            }
            state.output.push_back(event);
            if dropped > 0 {
                self.dropped.fetch_add(dropped, Ordering::Relaxed);
            }
            dropped
        } else {
            state.lifecycle.push_back(event);
            0
        };

        drop(state);
        self.ready.notify_one();
        Delivery::Delivered { dropped }
    }

    fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        drop(state);
        self.ready.notify_all();
    }
}

#[derive(Default)]
struct QueueState {
    lifecycle: VecDeque<Event>,
    output: VecDeque<Event>,
    closed: bool,
}

impl QueueState {
    fn pop(&mut self) -> Option<Event> {
        self.lifecycle
            .pop_front()
            .or_else(|| self.output.pop_front())
    }

    fn is_empty(&self) -> bool {
        self.lifecycle.is_empty() && self.output.is_empty()
    }
}

enum Delivery {
    Delivered { dropped: u64 },
    Closed,
}
