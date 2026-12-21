//! docs/spec/storage/outbox.md, Reconcile

use storage::{Carried, Replayed, StorageError};

use super::Handlers;
use super::registry::canonical;

impl Handlers {
    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn replayed(
        &mut self,
        call: &Carried,
        moved: bool,
    ) -> Result<Replayed, StorageError> {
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
        Ok(Replayed {
            id: call.id.clone(),
            id_paths,
            inserts,
            schema_hash: self.schema_hash.clone(),
            module_graph_hash: self.module_graph_hash.clone(),
            moved,
        })
    }
}
