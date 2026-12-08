//! Thread-safe stand-ins for the `Cell`s some renderables update while
//! rendering (a spinner's clock, a live render's shape).
//!
//! Not a port of an upstream module. [`Renderable`](crate::Renderable) is
//! `Send + Sync`, so state a renderable writes through `&self` cannot sit in
//! a `Cell`. These keep `Cell`'s `get`/`set` shape over atomics (an `f64` as
//! its bits), so the ported code around them reads as before and a render
//! takes no lock. See [docs/PORTING.md](https://buchochelliq-labs.github.io/rs-rich-cli/PORTING/#performance-notes)'s "Performance notes": an upstream
//! sync must not turn them back into `Cell`s.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A `Cell<f64>` over an `AtomicU64` holding [`f64::to_bits`].
pub(crate) struct AtomicF64(AtomicU64);

impl AtomicF64 {
    pub(crate) const fn new(value: f64) -> Self {
        AtomicF64(AtomicU64::new(value.to_bits()))
    }

    pub(crate) fn get(&self) -> f64 {
        f64::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub(crate) fn set(&self, value: f64) {
        self.0.store(value.to_bits(), Ordering::Relaxed);
    }
}

/// A `Cell<Option<f64>>`: the value's bits, and whether there is one.
pub(crate) struct AtomicOptionF64 {
    some: AtomicBool,
    bits: AtomicU64,
}

impl AtomicOptionF64 {
    pub(crate) const fn none() -> Self {
        AtomicOptionF64 {
            some: AtomicBool::new(false),
            bits: AtomicU64::new(0),
        }
    }

    pub(crate) fn get(&self) -> Option<f64> {
        self.some
            .load(Ordering::Acquire)
            .then(|| f64::from_bits(self.bits.load(Ordering::Relaxed)))
    }

    pub(crate) fn set(&self, value: Option<f64>) {
        match value {
            Some(value) => {
                self.bits.store(value.to_bits(), Ordering::Relaxed);
                self.some.store(true, Ordering::Release);
            }
            None => self.some.store(false, Ordering::Release),
        }
    }
}

/// A `Cell<Option<(usize, usize)>>`: a render's `(width, height)` shape.
pub(crate) struct AtomicShape {
    some: AtomicBool,
    width: AtomicUsize,
    height: AtomicUsize,
}

impl AtomicShape {
    pub(crate) const fn none() -> Self {
        AtomicShape {
            some: AtomicBool::new(false),
            width: AtomicUsize::new(0),
            height: AtomicUsize::new(0),
        }
    }

    pub(crate) fn get(&self) -> Option<(usize, usize)> {
        self.some.load(Ordering::Acquire).then(|| {
            (
                self.width.load(Ordering::Relaxed),
                self.height.load(Ordering::Relaxed),
            )
        })
    }

    pub(crate) fn set(&self, value: Option<(usize, usize)>) {
        match value {
            Some((width, height)) => {
                self.width.store(width, Ordering::Relaxed);
                self.height.store(height, Ordering::Relaxed);
                self.some.store(true, Ordering::Release);
            }
            None => self.some.store(false, Ordering::Release),
        }
    }
}

/// Lock `mutex`, taking the value over from a thread that panicked holding
/// it: a render-time cache holds plain data, so a poisoned one is still
/// sound. For the state no atomic holds (the progress columns' caches).
pub(crate) fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
