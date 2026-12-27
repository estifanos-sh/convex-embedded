use crate::store::receivers::Lifecycle;

impl<At> Lifecycle<'_, At> {
    #[must_use]
    pub fn gated(&self) -> bool {
        self.store.run.lock().is_some()
    }
}
