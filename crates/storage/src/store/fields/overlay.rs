//! docs/spec/fields/base.yaml, Device

use super::values::{paged, stays};
use crate::data::at_path;
use crate::error::StorageError;
use crate::store::Txn;
use crate::types::{BoundIds, KeptIds};

impl Txn<'_> {
    /// docs/spec/fields/base.yaml, Device;
    /// docs/spec/storage/ids.md, Unnamed
    pub(in crate::store) fn fields_overlay(
        &self,
        table: &str,
        id: &str,
        row: &mut value::Shared,
        (kept, before): (KeptIds, Option<&value::Object>),
    ) -> Result<BoundIds, StorageError> {
        let runtime = self.store().runtime(table)?;
        if runtime.def.merge_fields.is_empty() {
            return Ok(BoundIds::Row(kept));
        }
        // docs/spec/principles.yaml, Cost
        if self.held_none()? {
            let mut moved = false;
            for def in &runtime.def.merge_fields {
                let was = before.and_then(|doc| crate::data::at_path(doc, &def.field));
                moved |= before.is_some() && paged(row, &def.field)?.as_ref() != was;
            }
            if !moved {
                return Ok(BoundIds::Row(kept));
            }
        }
        let mut edits = Vec::new();
        for def in &runtime.def.merge_fields {
            let value = paged(row, &def.field)?;
            if let Some(view) = self.held_view((table, id, &def.field), value.as_ref(), before)? {
                edits.push((def.field.as_str(), stays(view)));
            }
        }
        let overlaid = (runtime.walk.as_ref())
            .is_some_and(|walk| edits.iter().any(|(field, _)| walk.field(field).is_some()));
        if let Some(patched) = crate::data::put_paths(row, edits)? {
            *row = patched;
        }
        Ok(BoundIds::of(kept, overlaid))
    }

    /// docs/spec/fields/disclosure.yaml, Manifest
    pub(in crate::store) fn fields_met(&self) {
        self.store()
            .met
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn fields_met_count(&self) -> u64 {
        self.store().met.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(in crate::store) fn fields_unheld(
        runtime: &crate::store::documents::TableRuntime,
        id: &str,
        stored: &[u8],
        fields: &[String],
        unheld: &mut Vec<(String, String)>,
    ) -> Result<(), StorageError> {
        if fields.is_empty() {
            return Ok(());
        }
        let roots: Vec<&str> = fields
            .iter()
            .map(|field| field.split('.').next().unwrap_or(field))
            .collect();
        let (picked, _) = runtime.layout.data.pick(stored, &roots)?;
        for field in fields {
            if at_path(&picked, field).is_none() {
                unheld.push((id.to_owned(), field.clone()));
            }
        }
        Ok(())
    }
}
