//! A thread-safe stand-in for `std::cell::Cell`, for the render-time state
//! some renderables keep (a spinner's start time, a live render's shape).
//!
//! Not a port of an upstream module: [`Renderable`](crate::Renderable) is
//! `Send + Sync`, so the state a renderable updates from `&self` cannot sit
//! in a `Cell`. A [`SyncCell`] keeps `Cell`'s `get`/`set` shape, so the
//! ported code around it reads as before.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// A `Cell<T>` that is `Sync`: a `Copy` value behind an uncontended lock.
#[derive(Default)]
pub(crate) struct SyncCell<T: Copy>(Mutex<T>);

impl<T: Copy> SyncCell<T> {
    pub(crate) const fn new(value: T) -> Self {
        SyncCell(Mutex::new(value))
    }

    pub(crate) fn get(&self) -> T {
        *lock(&self.0)
    }

    pub(crate) fn set(&self, value: T) {
        *lock(&self.0) = value;
    }
}

impl<T: Copy> Clone for SyncCell<T> {
    fn clone(&self) -> Self {
        SyncCell::new(self.get())
    }
}

impl<T: Copy + std::fmt::Debug> std::fmt::Debug for SyncCell<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SyncCell").field(&self.get()).finish()
    }
}

/// Lock `mutex`, taking the value over from a thread that panicked holding
/// it: render-time caches hold plain data, so a poisoned one is still sound.
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
