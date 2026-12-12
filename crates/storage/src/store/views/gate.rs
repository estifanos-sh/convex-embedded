use super::scoped;

scoped! {
    Gate
}

#[derive(Default)]
pub(crate) struct Held {
    run: bool,
}

impl Gate<'_> {
    pub(crate) fn write(&self) {
        self.store.gate.lock().run = true;
    }

    pub(crate) fn delete(&self) {
        self.store.gate.lock().run = false;
    }

    #[must_use]
    pub fn held(&self) -> bool {
        self.store.gate.lock().run
    }
}
