//! docs/spec/storage/durability.md, Marker; docs/spec/sync/keys.yaml, Slot

use binding::CoreEffect;
use storage::{EmbeddedStore, StorageError};

#[derive(Default)]
pub(super) struct Marker {
    name: Option<String>,
    ops: u32,
}

impl Marker {
    pub(super) fn name(&mut self, named: Option<String>) {
        self.name = named;
    }

    pub(super) fn fenced(
        &mut self,
        store: &EmbeddedStore,
        effects: &mut Vec<CoreEffect>,
    ) -> Result<(), StorageError> {
        let Some(name) = &self.name else {
            return Ok(());
        };
        let count = store.rooms().framed()?;
        self.ops = self.ops.wrapping_add(1);
        effects.push(CoreEffect::Mark {
            op: self.ops,
            name: name.clone(),
            count,
        });
        Ok(())
    }
}
