use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub(crate) struct Guarded<T>(Mutex<T>);

impl<T> Guarded<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, T> {
        #[cfg(feature = "counters")]
        let guard = lsm::counted::locked(&self.0, "store lock wait");
        #[cfg(not(feature = "counters"))]
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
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
