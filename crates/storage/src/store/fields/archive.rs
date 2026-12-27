//! docs/spec/mutations/revisions.yaml, Denial

use crate::keyspace::writes::Copy;
use value::{Object, Value};

use crate::data::put_path;
use crate::error::StorageError;
use crate::keyspace::fields::FieldPlace;
use crate::store::Txn;
use crate::types::{CommitResult, RetainedRevision};

impl Txn<'_> {
    /// docs/spec/mutations/revisions.yaml, Denial
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(in crate::store) fn fields_refused_archive(
        &self,
        place: &FieldPlace,
        value: Option<Value>,
        (mutation_id, time): (&str, f64),
        archived: &crate::store::held::Archived,
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Option<CommitResult>, StorageError> {
        let (table, id, field) = place;
        let doc = self.doc_before(table, id)?;
        let kept = if self.rev_refused_held(mutation_id, table, id)? {
            self.rev_refused_value(mutation_id, table, id)?
        } else {
            None
        };
        // docs/spec/mutations/revisions.yaml, Archive
        let whole = matches!(kept, Some(Value::Object(_)));
        let roomed = self.room_rowed(table, id)?;
        let (mut object, created) = match (kept, &doc) {
            (Some(Value::Object(kept)), _) => (kept, doc.as_ref()),
            (_, Some(doc)) if !roomed => (Object::clone(doc), Some(doc)),
            _ if value.is_some() || doc.is_some() => (Object::new(), doc.as_ref()),
            _ => return Ok(None),
        };
        let creation_time =
            if let Some(Value::Float64(time)) = created.and_then(|doc| doc.get("_creationTime")) {
                *time
            } else {
                let writes = self.writes();
                match writes.copy(writes.doc(table, id)?)? {
                    Some(Copy::Gone { last, .. }) => match last.get("_creationTime") {
                        Some(Value::Float64(time)) => *time,
                        _ => 0.0,
                    },
                    _ => 0.0,
                }
            };
        object.remove("_id");
        object.remove("_creationTime");
        put_path(&mut object, field, value);
        let push = self.queued_push_held(mutation_id)?;
        // docs/spec/mutations/revisions.yaml, Archive
        let mut collaborative = match push
            .as_ref()
            .and_then(|push| crate::store::revision::Images::new(&push.after_images).get(table, id))
        {
            Some(crate::push::Image::Value { collaborative, .. }) => collaborative.clone(),
            _ => Vec::new(),
        };
        collaborative.push(field.clone());
        let images = [crate::push::Image::Value {
            table: table.clone(),
            row_id: id.clone(),
            value: Value::Object(object),
            creation_time,
            collaborative,
        }];
        let now = self.store().clock.lock().reading.now_ms();
        let retained: Vec<_> = self
            .archive_row_image(mutation_id, images.first(), table, id, now)?
            .into_iter()
            .collect();
        let written = self.queued_written(mutation_id)?.unwrap_or_default();
        let archive = crate::store::revision::Archive {
            mutation_id,
            time,
            left: &crate::store::revision::Left::default(),
            written: &crate::store::revision::Written::new(push.as_ref(), &written),
            whole,
            refused: match archived {
                crate::store::held::Archived::Refused(rejection, data) => Some(
                    crate::store::revision::Refused::of(*rejection, data.as_deref()),
                ),
                crate::store::held::Archived::Replaced => None,
            },
        };
        let listed = self.rev_list_archived(
            &archive,
            &crate::store::revision::Images::new(&images),
            (&retained, None),
            now,
        )?;
        flipped.extend(retained);
        Ok(listed)
    }
}
