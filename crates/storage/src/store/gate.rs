use crate::store::receivers::scoped;

scoped! {
    Gate
}

impl Gate<'_> {
    #[must_use]
    pub fn held(&self) -> bool {
        self.store.run.lock().is_some()
    }
}
