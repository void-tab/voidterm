//! A wake-up from a reader thread to the task that pumps a session.
//!
//! The UI pumps a session on the thread that owns its [`vt::Terminal`], while output
//! arrives on a reader thread. Polling on a fixed timer would keep the UI waking while
//! the child is idle; instead the reader signals this [`Wake`] when it ships output or
//! closes, and the pump task parks on [`Wake::wait`] until then (or until a deadline
//! of its own, such as cursor blink).
//!
//! The signal is a one-shot flag guarded by the same lock as the waker, so a notify
//! that lands between a pump's last drain and its wait is not lost.

use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

/// The reader's end: cheap to clone, and safe to signal from any thread.
#[derive(Clone, Debug, Default)]
pub struct Wake {
    state: Arc<Mutex<WakeState>>,
}

#[derive(Debug, Default)]
struct WakeState {
    /// A notification arrived that no wait has consumed yet.
    woken: bool,
    /// The task parked in [`Wake::wait`], when there is one.
    waker: Option<Waker>,
}

impl Wake {
    /// A signal that has not been raised yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, WakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Signal that new work is waiting.
    ///
    /// Wakes a task parked in [`wait`](Self::wait), and remembers the signal when no
    /// task is parked yet so the next wait returns immediately.
    pub fn notify(&self) {
        let waker = {
            let mut state = self.lock();
            state.woken = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// A future that resolves after the next notification.
    ///
    /// A notification that arrived before the wait is consumed by the first poll.
    pub fn wait(&self) -> Wait {
        Wait { wake: self.clone() }
    }
}

/// The future returned by [`Wake::wait`].
#[derive(Debug)]
pub struct Wait {
    wake: Wake,
}

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let mut state = this.wake.lock();
        if state.woken {
            state.woken = false;
            return Poll::Ready(());
        }
        state.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;

    struct Counter(AtomicUsize);

    impl std::task::Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn poll_wait(wait: Pin<&mut Wait>, counter: &Arc<Counter>) -> Poll<()> {
        let waker = Waker::from(Arc::clone(counter));
        let mut context = Context::from_waker(&waker);
        wait.poll(&mut context)
    }

    #[test]
    fn a_notification_before_the_wait_is_not_lost() {
        let wake = Wake::new();
        let counter = Arc::new(Counter(AtomicUsize::new(0)));
        let mut wait = Box::pin(wake.wait());

        wake.notify();
        assert_eq!(poll_wait(wait.as_mut(), &counter), Poll::Ready(()));
        // Consuming the signal makes the next wait park instead of spinning.
        assert_eq!(poll_wait(wait.as_mut(), &counter), Poll::Pending);
    }

    #[test]
    fn a_notification_wakes_a_parked_wait() {
        let wake = Wake::new();
        let counter = Arc::new(Counter(AtomicUsize::new(0)));
        let mut wait = Box::pin(wake.wait());

        assert_eq!(poll_wait(wait.as_mut(), &counter), Poll::Pending);
        wake.notify();
        assert_eq!(counter.0.load(Ordering::Relaxed), 1);
        assert_eq!(poll_wait(wait.as_mut(), &counter), Poll::Ready(()));
    }
}
