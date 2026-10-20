//! The calls the outbox carried past a store that was reset, or past a commit that did not reach
//! it, queued again under this version (docs/laws/contracts.md, "The outbox").

use storage::{EmbeddedStore, Replayed, StorageError};
use value::Hex;

use super::registry::canonical;
use super::Handlers;

impl Handlers {
    /// Queues again, in the order they were written, the current partition's calls the outbox
    /// holds and the store does not, each under ids this partition mints for the rows it
    /// inserts. Answers whether it queued any.
    pub(crate) fn carry(&mut self, store: &EmbeddedStore) -> Result<bool, StorageError> {
        let carried = store.outbox().carry()?;
        let queued = !carried.is_empty();
        for call in carried {
            let mut id_paths = Vec::new();
            if let Some(walk) = self
                .registry
                .get(canonical(&call.path))
                .and_then(|function| function.walk.as_ref())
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
                seed: format!("rng_{}", Hex::encode(&self.entropy.read()[..12])),
            })?;
        }
        Ok(queued)
    }
}
