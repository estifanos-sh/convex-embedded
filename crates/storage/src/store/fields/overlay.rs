//! docs/spec/fields/log.yaml

use sequence::fold::Row;
use sequence::{Kind, Writer};
use value::Value;

use super::filed::Stored;
use super::places::at_place;
use super::values::{paged, stays};
use crate::data::at_path;
use crate::error::StorageError;
use crate::fields::{Logged, engine};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::store::Txn;
use crate::types::{BoundIds, KeptIds};

impl Txn<'_> {
    /// docs/spec/fields/log.yaml, Feed; docs/spec/fields/base.yaml, Device;
    /// docs/spec/storage/ids.md, Unnamed
    pub(in crate::store) fn fields_overlay(
        &self,
        table: &str,
        id: &str,
        row: &mut value::Shared,
        (kept, stored): (KeptIds, Stored),
    ) -> Result<BoundIds, StorageError> {
        let runtime = self.store().runtime(table)?;
        if runtime.def.merge_fields.is_empty() {
            return Ok(BoundIds::Row(kept));
        }
        let identity = self.fields_identity();
        let mut held = None;
        let mut edits = Vec::new();
        for (def, kind) in runtime.def.merge_fields.iter().zip(&runtime.kinds) {
            if crate::store::held::holds(kind) {
                let value = paged(row, &def.field)?;
                if let Some(view) =
                    self.held_view((table, id, &def.field), value.as_ref(), stored)?
                {
                    edits.push((def.field.as_str(), stays(view)));
                }
                continue;
            }
            let at = Place {
                identity: &identity,
                table,
                row: id,
                field: &def.field,
            };
            let (landed, unlanded) = self
                .driver
                .keys(&mut |keys| keys.field_meta_read(at))?
                .map_or((false, false), |meta| {
                    (meta.landed(), meta.unlanded().is_some())
                });
            if !landed && !unlanded {
                continue;
            }
            if held.is_none() {
                held = Some(self.doc_before(table, id)?);
            }
            let kept = match held.as_ref().and_then(Option::as_ref) {
                Some(doc) => at_path(doc, &def.field).cloned(),
                None if landed => {
                    let place = (table.to_owned(), id.to_owned(), def.field.clone());
                    let kind = self.fields_kind(table, &def.field)?;
                    stays(self.fields_value(&place, &kind)?)
                }
                // docs/spec/fields/log.yaml, Lapsed
                None => {
                    let place = (table.to_owned(), id.to_owned(), def.field.clone());
                    let Some(value) = self.fields_typed_last(&place)? else {
                        continue;
                    };
                    stays(value)
                }
            };
            edits.push((def.field.as_str(), kept));
        }
        let overlaid = (runtime.walk.as_ref())
            .is_some_and(|walk| edits.iter().any(|(field, _)| walk.field(field).is_some()));
        if let Some(patched) = crate::data::put_paths(row, edits)? {
            *row = patched;
        }
        Ok(BoundIds::of(kept, overlaid))
    }

    /// docs/spec/sync/reclaim.yaml, Fresh
    pub(super) fn fields_pushed(&self, commit_seq: i64) -> Result<Option<Writer>, StorageError> {
        let identity = self.fields_identity();
        let current = self.fields_replica()?.writer;
        let Some(record) = self.read_replica_for_identity(&identity)? else {
            return Ok(current);
        };
        let of = record.writer_of(commit_seq);
        if of == record.replica() {
            return Ok(current);
        }
        Ok(Some(of.writer()))
    }

    /// docs/spec/mutations/revisions.yaml, Named
    pub(in crate::store) fn fields_images(
        &self,
        push: &crate::push::Push,
    ) -> Result<Vec<(FieldPlace, Value)>, StorageError> {
        let identity = self.fields_identity();
        let Some(writer) = self.fields_pushed(push.commit_seq)? else {
            return Ok(Vec::new());
        };
        let mut images = Vec::with_capacity(push.fields.len());
        let dot = push.counter + 1;
        for wrote in &push.fields {
            let place = (
                wrote.table.clone(),
                wrote.row_id.clone(),
                wrote.field.clone(),
            );
            let Some(ordinal) = self
                .driver
                .keys(&mut |keys| keys.field_own_read(at_place(&identity, &place), &writer, dot))?
            else {
                continue;
            };
            let Some(Logged::Held(authored, _)) = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at_place(&identity, &place), ordinal))?
            else {
                continue;
            };
            if push.after_images.iter().any(|image| {
                matches!(
                    image,
                    crate::push::Image::Value { table, row_id, value: Value::Object(fields), .. }
                        if *table == wrote.table
                            && *row_id == wrote.row_id
                            && at_path(fields, &wrote.field).is_some()
                )
            }) {
                continue;
            }
            let kind = self.fields_kind(&place.0, &place.2)?;
            let mut value = self.fields_image(&place, &kind, &authored)?;
            let runtime = self.store().runtime(&place.0)?;
            self.localize_ids(&runtime.def, &place.2, &mut value)?;
            images.push((
                (
                    wrote.table.clone(),
                    wrote.row_id.clone(),
                    wrote.field.clone(),
                ),
                value,
            ));
        }
        Ok(images)
    }

    /// docs/spec/mutations/revisions.yaml, Named
    pub(super) fn fields_image(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        authored: &Row,
    ) -> Result<Value, StorageError> {
        if let Some(kept) = self.fields_kept(place, authored)? {
            return Ok(kept);
        }
        self.fields_view(place, kind, authored)?.map_err(engine)
    }
}
