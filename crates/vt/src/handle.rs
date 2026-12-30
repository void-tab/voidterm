//! Owned libghostty-vt handles.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::{
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

/// An owned handle that frees itself on drop and never leaves the thread that created it.
///
/// libghostty-vt objects are single-threaded, so the type is `!Send` and `!Sync`
/// by construction. Raw handles never cross the facade: everything public owns one of
/// these or borrows from one.
pub(crate) struct Owned<T: Copy> {
    raw: T,
    free: unsafe extern "C" fn(T),
    _thread_bound: PhantomData<Rc<()>>,
}

impl<T: Copy> Owned<T> {
    /// Take ownership of a live handle.
    ///
    /// # Safety
    ///
    /// `raw` must be a live handle that nothing else owns, and `free` must be the
    /// destructor libghostty-vt documents for that handle type.
    pub(crate) unsafe fn new(raw: T, free: unsafe extern "C" fn(T)) -> Self {
        Self {
            raw,
            free,
            _thread_bound: PhantomData,
        }
    }

    /// The raw handle, for calls inside this crate.
    pub(crate) fn raw(&self) -> T {
        self.raw
    }

    /// The handle's slot, for the libghostty-vt calls that populate a pre-allocated handle
    /// in place (a `ghostty_*_get` with a handle-typed out parameter).
    pub(crate) fn raw_mut(&mut self) -> &mut T {
        &mut self.raw
    }
}

impl<T: Copy> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: the constructor's contract is that this handle is live and unowned,
        // and `free` is its documented destructor; nothing can use it after this.
        unsafe { (self.free)(self.raw) }
    }
}

/// Run an FFI callback body, logging instead of unwinding into C.
///
/// The `context` names the callback in the log line. The panic is swallowed either way, so
/// callers only have to decide what value a failed callback returns.
pub(crate) fn guard_ffi<R>(context: &str, f: impl FnOnce() -> R) -> std::thread::Result<R> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Ok(value),
        Err(payload) => {
            tracing::error!("vt: panic in {context}");
            Err(payload)
        }
    }
}
