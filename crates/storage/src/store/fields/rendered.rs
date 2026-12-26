//! docs/spec/fields/kinds.yaml, Opaque

use rustc_hash::FxHashMap;
use value::Value;

use super::values::stays;
use crate::data::put_path;
use crate::error::StorageError;
use crate::keyspace::fields::FieldPlace;
use crate::store::Txn;
use crate::types::WriteBatch;

impl Txn<'_> {
    pub(in crate::store) fn fields_rendered(
        batch: &mut WriteBatch<'_>,
        rendered: &[(FieldPlace, Value)],
    ) -> Result<(), StorageError> {
        if rendered.is_empty() {
            return Ok(());
        }
        let mut by_row: FxHashMap<(&str, &str), Vec<(&str, &Value)>> = FxHashMap::default();
        for ((table, row, field), value) in rendered {
            by_row
                .entry((table.as_str(), row.as_str()))
                .or_default()
                .push((field.as_str(), value));
        }
        for write in &mut batch.doc_writes {
            #[cfg(feature = "counters")]
            crate::COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(fields) = by_row.remove(&(write.table.as_str(), write.id.as_str())) else {
                continue;
            };
            let mut document = Value::decode(&write.data).map_err(|refusal| {
                StorageError::undecoded("a batch's document", refusal.to_string())
            })?;
            if let Value::Object(object) = &mut document {
                for (field, value) in fields {
                    put_path(object, field, stays(value.clone()));
                }
                write.data = std::borrow::Cow::Owned(document.encode());
            }
            if by_row.is_empty() {
                break;
            }
        }
        Ok(())
    }
}
