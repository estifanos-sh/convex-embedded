use super::scoped;

scoped! {
    /// A mutation holds the gate from its first read until its commit or failure. The core
    /// queues replication inputs and runs no maintenance while it is held.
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
