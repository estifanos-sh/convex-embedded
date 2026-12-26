//! docs/spec/fields/log.yaml

use value::Value;

use super::places::at_place;
use crate::data::at_path;
use crate::error::StorageError;
use crate::fields::Meta;
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::FieldWrite;

impl Txn<'_> {
    /// docs/spec/sync/reset.md, Unreached
    pub(crate) fn fields_unreached(
        &self,
        place: &FieldPlace,
        unprinted: &mut Vec<(String, [u8; 8])>,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let stood = self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(Meta::into_unlanded)
            .map(|unlanded| unlanded.grant);
        if let Some(stood) = stood {
            self.fields_let_go(place)?;
            self.fields_spend(place, &stood, unprinted)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded
    pub(crate) fn fields_proof(&self, place: &FieldPlace) -> Result<String, StorageError> {
        let identity = self.fields_identity();
        let base = self
            .driver
            .keys(&mut |keys| keys.field_meta_read(at_place(&identity, place)))?
            .and_then(Meta::into_unlanded)
            .map(|unlanded| unlanded.base);
        if let Some(base) = base {
            return Ok(base);
        }
        let doc = self.doc_before(&place.0, &place.1)?;
        let held = doc
            .as_ref()
            .and_then(|doc| at_path(doc, &place.2))
            .unwrap_or(&Value::Null);
        self.fields_proved(place, held.clone())
    }

    pub(crate) fn fields_landing(&self, push: &crate::push::Push) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        for image in &push.after_images {
            let crate::push::Image::Value {
                table,
                row_id,
                value,
                collaborative,
                ..
            } = image
            else {
                continue;
            };
            for field in collaborative {
                let shown =
                    matches!(value, Value::Object(fields) if at_path(fields, field).is_some());
                if shown
                    || push.fields.iter().any(|row| {
                        &row.field == field && &row.table == table && &row.row_id == row_id
                    })
                {
                    continue;
                }
                let row = row_id.to_owned();
                let at = Place {
                    identity: &identity,
                    table,
                    row: &row,
                    field,
                };
                let waits = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at))?
                    .is_some_and(|meta| meta.unlanded().is_some());
                if waits {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    #[cfg(feature = "counters")]
    pub(crate) fn fields_stall(&self) -> Result<Vec<String>, StorageError> {
        let identity = self.fields_identity();
        let followed = self.fields_followed()?;
        let mut out = Vec::new();
        for follow in followed {
            let place = (follow.table, follow.row, follow.field);
            let meta = self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at_place(&identity, &place)))?
                .unwrap_or_default();
            if meta.landed() && meta.unlanded().is_none() {
                continue;
            }
            let unlanded = meta.unlanded().map_or_else(
                || "none".to_owned(),
                |unlanded| {
                    format!(
                        "writes={} opened={} upTo={}",
                        unlanded.next, unlanded.opened, unlanded.grant.up_to
                    )
                },
            );
            let grant = self
                .driver
                .keys(&mut |keys| keys.field_grant_read(at_place(&identity, &place)))?
                .map_or(-1, |grant| grant.up_to);
            out.push(format!(
                "{}.{}.{} landed={} next={} cursor={:?} grant={grant} unlanded[{unlanded}]",
                place.0,
                place.1,
                place.2,
                meta.landed(),
                meta.next,
                meta.cursor.map(|cursor| cursor.ts)
            ));
        }
        Ok(out)
    }

    pub(in crate::store) fn fields_held_before(
        &self,
        writes: &[FieldWrite],
    ) -> Result<Vec<Option<Value>>, StorageError> {
        let identity = self.fields_identity();
        writes
            .iter()
            .map(|write| {
                let at = Place {
                    identity: &identity,
                    table: &write.row.table,
                    row: &write.row.document_id,
                    field: &write.field,
                };
                let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
                if stored.is_some_and(|meta| meta.landed() || meta.unlanded().is_some()) {
                    return Ok(None);
                }
                let Some(doc) = self.doc_before(&write.row.table, &write.row.document_id)? else {
                    return Ok(None);
                };
                let Some(value) = at_path(&doc, &write.field).cloned() else {
                    return Ok(None);
                };
                let runtime = self.store().runtime(&write.row.table)?;
                self.lineage(&runtime, &write.field, value).map(Some)
            })
            .collect()
    }

    /// docs/spec/fields/disclosure.yaml, Absent
    pub(in crate::store) fn fields_absent_before(
        &self,
        writes: &[FieldWrite],
    ) -> Result<Vec<bool>, StorageError> {
        let identity = self.fields_identity();
        writes
            .iter()
            .map(|write| {
                let held = self.driver.keys(&mut |keys| {
                    keys.field_meta_read(Place {
                        identity: &identity,
                        table: &write.row.table,
                        row: &write.row.document_id,
                        field: &write.field,
                    })
                })?;
                if held.is_some() {
                    return Ok(false);
                }
                self.fields_absent(&write.row.table, &write.row.document_id, &write.field)
            })
            .collect()
    }

    fn fields_absent(&self, table: &str, row: &str, field: &str) -> Result<bool, StorageError> {
        let runtime = self.store().runtime(table)?;
        let optional = runtime
            .def
            .merge_fields
            .iter()
            .any(|def| def.field == field && def.optional);
        if !optional {
            return Ok(false);
        }
        let held = self.doc_before(table, row)?;
        Ok(held.is_none_or(|doc| doc.get(field).is_none()))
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

    /// docs/spec/fields/log.yaml, Followed
    pub(crate) fn fields_wanting(&self) -> bool {
        !self.store().fields.lock().wanted.is_empty()
    }

    pub(crate) fn fields_follow_wanted(&self) -> Result<(), StorageError> {
        let wanted = self.store().fields.lock().wanted.clone();
        if wanted.is_empty() {
            return Ok(());
        }
        let identity = self.fields_identity();
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                for place in &wanted {
                    let at = at_place(&identity, place);
                    if keys.field_meta_read(at)?.is_none() {
                        keys.field_meta_write(at, &Meta::default())?;
                    }
                }
                Ok(())
            })
        })?;
        let mut residents = self.store().fields.lock();
        residents.wanted.clear();
        residents.changed.extend(wanted);
        Ok(())
    }
}
