use super::FieldAt;
use super::{scoped, subviews};
use crate::store::StorageError;
use crate::types::{
    CommitOptions, CommitResult, FieldCut, InventoryCursor, InventoryPage, WriteBatch,
};

scoped! {
    Recovery,
    Inventory,
    Cut,
}

subviews!(Recovery {
    inventory: Inventory,
    cut: Cut,
});

impl Inventory<'_> {
    /// Every merge field this store holds, `limit` at a time after `after`, without changing any.
    pub fn list(
        &self,
        after: Option<&InventoryCursor>,
        limit: usize,
    ) -> Result<InventoryPage, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.recovery_inventory_read(after, limit)))
    }
}

impl Cut<'_> {
    /// One held field's history, read in one transaction so no write lands inside it.
    pub fn read(&self, at: &FieldAt<'_>) -> Result<FieldCut, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.recovery_cut_read(at)))
    }

    /// Reinstates `cut` at `at` through the ordinary restore commit. A cut restores only onto its
    /// own field, and only while that field is absent or still at the cut's epoch.
    pub fn restore(&self, at: &FieldAt<'_>, cut: &FieldCut) -> Result<CommitResult, StorageError> {
        let cut = FieldCut::decode(&cut.encode())?;
        if (at.table, at.row_id, at.field)
            != (cut.table.as_str(), cut.row_id.as_str(), cut.field.as_str())
        {
            return Err(StorageError::Unsatisfiable(
                "field cut refused: it belongs to another field".to_owned(),
            ));
        }
        if let Some(manifest) = self.store.merge().manifest().read(at)? {
            if manifest.epoch != cut.epoch {
                return Err(StorageError::Unsatisfiable(
                    "field cut refused: the field has moved to another epoch".to_owned(),
                ));
            }
        }
        self.store.doc().commit(
            WriteBatch {
                merge_restores: vec![cut.restore()],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
    }
}
