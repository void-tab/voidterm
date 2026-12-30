//! A byte-bounded queue for plugin traffic.
//!
//! Both directions of the plugin protocol pass through this queue: plugin messages the host
//! has not dispatched yet, and host messages a plugin has not read yet. Both are bounded by
//! bytes and by item count, so a plugin can neither make the host buffer without limit nor
//! block a host thread on a pipe it refuses to read.
//!
//! Producers never block. When the queue is full, [`Queue::try_push`] hands the item back and
//! the caller treats the plugin as unresponsive.

use std::{
    collections::VecDeque,
    sync::{Condvar, Mutex, MutexGuard},
};

/// A bounded queue of items with a byte budget.
pub struct Queue<T> {
    state: Mutex<State<T>>,
    not_empty: Condvar,
    max_bytes: usize,
    max_items: usize,
}

struct State<T> {
    items: VecDeque<(usize, T)>,
    bytes: usize,
    closed: bool,
}

impl<T> Queue<T> {
    /// A queue holding at most `max_bytes` and `max_items`.
    pub fn new(max_bytes: usize, max_items: usize) -> Self {
        Self {
            state: Mutex::new(State {
                items: VecDeque::new(),
                bytes: 0,
                closed: false,
            }),
            not_empty: Condvar::new(),
            max_bytes,
            max_items,
        }
    }

    /// Queue an item of `bytes` bytes without blocking.
    ///
    /// Returns the item back when the queue is full or closed.
    pub fn try_push(&self, bytes: usize, item: T) -> Result<(), T> {
        let mut state = self.lock();
        if state.closed
            || state.items.len() >= self.max_items
            || state.bytes.saturating_add(bytes) > self.max_bytes
        {
            return Err(item);
        }
        state.bytes += bytes;
        state.items.push_back((bytes, item));
        drop(state);
        self.not_empty.notify_one();
        Ok(())
    }

    /// Take the next item, blocking until one arrives or the queue is closed.
    ///
    /// Returns `None` once a closed queue is drained.
    pub fn pop(&self) -> Option<T> {
        let mut state = self.lock();
        loop {
            if let Some((bytes, item)) = state.items.pop_front() {
                state.bytes -= bytes;
                drop(state);
                self.not_empty.notify_one();
                return Some(item);
            }
            if state.closed {
                return None;
            }
            state = self
                .not_empty
                .wait(state)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }

    /// Close the queue: queued items are discarded and the consumer is woken.
    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.items.clear();
        state.bytes = 0;
        drop(state);
        self.not_empty.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_items_past_the_item_limit() {
        let queue = Queue::new(1024, 2);
        assert!(queue.try_push(1, 1).is_ok());
        assert!(queue.try_push(1, 2).is_ok());
        assert_eq!(queue.try_push(1, 3), Err(3));
    }

    #[test]
    fn rejects_items_past_the_byte_limit() {
        let queue = Queue::new(10, 100);
        assert!(queue.try_push(6, 1).is_ok());
        assert_eq!(queue.try_push(5, 2), Err(2));
        assert_eq!(queue.pop(), Some(1));
        assert!(queue.try_push(5, 3).is_ok());
    }

    #[test]
    fn close_discards_queued_items_and_wakes_the_consumer() {
        let queue = Queue::new(1024, 4);
        queue.try_push(1, 1).expect("push");
        queue.close();
        assert_eq!(queue.pop(), None);
        assert_eq!(queue.try_push(1, 2), Err(2));
    }

    #[test]
    fn a_consumer_waits_for_a_producer() {
        let queue = std::sync::Arc::new(Queue::new(1024, 4));
        let consumer = std::sync::Arc::clone(&queue);
        let handle = std::thread::spawn(move || consumer.pop());
        std::thread::sleep(std::time::Duration::from_millis(20));
        queue.try_push(1, 7).expect("push");
        assert_eq!(handle.join().expect("join"), Some(7));
    }
}
