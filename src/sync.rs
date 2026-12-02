use std::sync::{Mutex, MutexGuard, PoisonError};

/// Locks `mutex`, carrying on if a panicking thread poisoned it.
// why: every critical section in this crate is a plain field update, so a poisoned lock still
// holds valid data, and one guild's panic must not take the others down
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
