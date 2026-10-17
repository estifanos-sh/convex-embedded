use std::sync::{Mutex, MutexGuard, PoisonError};

/// A mutex whose guarded state is coherent at every release point, so a poisoned lock is taken
/// as it stands rather than propagated as a panic.
#[derive(Default)]
pub(crate) struct Guarded<T>(Mutex<T>);

impl<T> Guarded<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lock when no one holds it; `None` while another thread does.
    pub(crate) fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        match self.0.try_lock() {
            Ok(guard) => Some(guard),
            Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    pub(crate) fn write(&self, value: T) {
        *self.lock() = value;
    }
}

impl<T: Clone> Guarded<T> {
    pub(crate) fn read(&self) -> T {
        self.lock().clone()
    }
}

impl From<&Guarded<std::sync::Arc<str>>> for String {
    fn from(key: &Guarded<std::sync::Arc<str>>) -> Self {
        key.read().as_ref().to_owned()
    }
}
