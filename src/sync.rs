//! Locking helper shared by the long-lived threads.

use std::sync::{Mutex, MutexGuard};

pub trait LockExt<T> {
    /// Lock, ignoring poisoning. A panic in one thread must not make every
    /// other thread of the daemon panic on its next lock; everything guarded
    /// here stays consistent between statements.
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}
