//! The calls the outbox carried past a store that was reset, or past a commit that did not reach
//! it, queued again under this version (docs/spec/storage/outbox.md, Reconcile).

use storage::{EmbeddedStore, Replayed, Restored, StorageError};

use super::registry::canonical;
use super::Handlers;

impl Handlers {
    /// Queues again, in the order they were written, the current partition's calls the outbox
    /// holds and the store does not, each under ids this partition mints for the rows it
    /// inserts, then the rows and files it kept (docs/spec/storage/outbox.md, Restored).
    pub(crate) fn carry(
        &mut self,
        store: &EmbeddedStore,
    ) -> Result<(bool, Restored), StorageError> {
        let carried = store.outbox().carry()?;
        let queued = !carried.is_empty();
        for call in carried {
            let mut id_paths = Vec::new();
            if let Some(function) = self.registry.get(canonical(&call.path)) {
                if let Some(walk) = &self.registry.declared(function)?.walk {
                    walk.references(&call.args, "", &mut id_paths);
                }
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
