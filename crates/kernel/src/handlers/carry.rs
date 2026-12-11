//! docs/spec/storage/outbox.md, Reconcile

use storage::{EmbeddedStore, Replayed, Restored, StorageError};

use super::Handlers;
use super::registry::canonical;

impl Handlers {
    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn carry(
        &mut self,
        store: &EmbeddedStore,
    ) -> Result<(bool, Restored), StorageError> {
        let carried = store.outbox().carry()?;
        let queued = !carried.is_empty();
        for call in carried {
            let mut id_paths = Vec::new();
            if let Some(function) = self.registry.get(canonical(&call.path))
                && let Some(walk) = &self.registry.declared(function)?.walk
            {
                walk.references(&call.args, "", &mut id_paths);
            }
            id_paths.sort();
            id_paths.dedup();
            let inserts = call
                .inserts
                .iter()
                .map(|(table, _)| self.ids.fresh(table))
                .collect();
            store.outbox().replay(Replayed {
                id: call.id,
                id_paths,
                inserts,
                schema_hash: self.schema_hash.clone(),
                module_graph_hash: self.module_graph_hash.clone(),
            })?;
        }
        store.outbox().carried()?;
        let restored = store.outbox().restore()?;
        Ok((queued || restored.written > 0, restored))
    }
}
