use super::{
    merge_effect_id, merge_hydrated_field_key, merge_repository_intent, merge_update_intent,
    merge_wire_op, EmbeddedStore, FieldAt, FxHashMap, FxHashSet, InitialMergeValue,
    MergeAuthorField, MergeField, MergeWriterReservation, StorageError, Txn, WriteBatch,
};

impl EmbeddedStore {
    pub(super) fn merge_author_field(
        &self,
        request: crate::field::MergeFieldAuthorRequest,
    ) -> Result<MergeAuthorField, StorageError> {
        let field = MergeAuthorField {
            table: request.table,
            row_id: request.row_id,
            field: request.field,
            kind: request.kind,
        };
        FieldAt::decode(&field.at())?;
        let definition = self.def(&field.table)?;
        if definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == field.field)
            .is_none_or(|candidate| candidate.kind != field.kind)
        {
            return Err(StorageError::Unsatisfiable(
                "merge field author does not match the field schema".to_owned(),
            ));
        }
        Ok(field)
    }
}

/// A group is authored against the field's history; a replica that has only a disclosed
/// manifest would author against the empty field and stand its group on a lineage it has never
/// seen.
fn require_held(manifest: &crate::types::MergeFieldManifest) -> Result<(), StorageError> {
    if manifest.held {
        return Ok(());
    }
    Err(StorageError::FieldPending(format!(
        "{}.{} of {}",
        manifest.table, manifest.field, manifest.row_id
    )))
}

impl Txn<'_> {
    pub(super) fn read_plain_field_value(
        &self,
        table: &str,
        id: &str,
        field: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let Some(row) = self.doc_read(table, id)? else {
            return Ok(None);
        };
        crate::data::Data::value_at(&row, field)
    }

    pub(super) fn merge_kind(
        &self,
        table: &str,
        field: &str,
    ) -> Result<Option<crate::types::MergeFieldKind>, StorageError> {
        Ok(self
            .store()
            .def(table)?
            .merge_fields
            .iter()
            .find(|declared| declared.field == field)
            .map(|declared| declared.kind))
    }

    /// A set field's members are held to the member validator its schema declares, on every
    /// path an update reaches the field by.
    pub(super) fn merge_member_check(
        &self,
        at: &FieldAt<'_>,
        update: &[u8],
    ) -> Result<(), StorageError> {
        let definition = self.store().def(at.table)?;
        let member = definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == at.field)
            .and_then(|field| field.member.as_ref());
        member.map_or(Ok(()), |member| {
            crate::field::MemberSchema::new(member).check(update)
        })
    }

    pub(super) fn merge_repository_intent_apply(
        &self,
        request: crate::types::MergeRepositoryIntent,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<Applied, StorageError> {
        let manifest = self.merge_intent_manifest(&request)?;
        let cache_key = merge_hydrated_field_key(&manifest);
        let doc = self
            .store()
            .resident_fields
            .lock()
            .remove(&cache_key)
            .map_or_else(|| self.merge_repository_hydrate(&manifest), Ok)?;
        // A plan authors under its reservation; an initializer authors as the seed actor.
        let actor = reservation.map_or(crate::field::SEED_ACTOR, |reservation| reservation.actor);
        let mut doc = doc;
        let definition = self.store().def(&request.table)?;
        let shape = definition
            .merge_fields
            .iter()
            .find(|candidate| candidate.field == request.field)
            .and_then(|field| field.shape.as_ref());
        // Once authored, a write's group travels as the bytes it is: the deployment admits it as
        // it stands and never authors it again.
        let written = written(&request);
        let intent = if written {
            merge_update_intent()
        } else {
            merge_repository_intent(&request.intent)
        };
        let crate::types::MergeRepositoryIntent {
            ordinal,
            table,
            row_id,
            field,
            kind,
            intent: requested,
            created_time,
        } = request;
        let authored = crate::field::apply_repository_intent(
            &mut doc,
            kind,
            shape,
            actor,
            reservation.map(|value| value.counter),
            requested,
        )?;
        self.store().resident_fields.lock().write(&cache_key);
        let Some(authored) = authored else {
            return Ok((None, manifest, doc, Vec::new()));
        };
        let crate::field::Authored {
            frame: payload,
            assigned,
        } = authored;
        if payload.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "merge repository intent produced an empty update".to_owned(),
            ));
        }
        let hash = crate::types::payload_digest(&payload);
        let at = FieldAt::new(&table, &row_id, &field);
        if written {
            self.merge_member_check(&at, &payload)?;
        }
        // The group names its writer and counter, so its digest tells this effect from every
        // other replica's at the same commit and place.
        let effect_id = merge_effect_id(created_time, ordinal, &at, &hash);
        let effect = crate::types::MergeEffectRecord {
            effect_id,
            table,
            row_id,
            field,
            kind,
            hash,
            payload,
            intent: Some(intent),
            status: crate::types::MergeEffectStatus::Pending,
            append_cursor: None,
            created_time,
        };
        let next_manifest = self.merge_intent_publish(manifest, &effect, reservation)?;
        Ok((Some(effect), next_manifest, doc, assigned))
    }

    fn merge_intent_manifest(
        &self,
        request: &crate::types::MergeRepositoryIntent,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        crate::types::MergeRepositoryIntent::decode(request)?;
        let manifest = self.ensure_merge_manifest(request)?;
        require_held(&manifest)?;
        Ok(manifest)
    }

    fn merge_intent_publish(
        &self,
        manifest: crate::types::MergeFieldManifest,
        effect: &crate::types::MergeEffectRecord,
        reservation: Option<&MergeWriterReservation>,
    ) -> Result<crate::types::MergeFieldManifest, StorageError> {
        self.merge_effect_append(effect)?;
        // A plan authors under its reservation; an initializer authors as the seed actor, which
        // no writer is.
        if let Some(reservation) = reservation {
            self.merge_writer_state_persist(&effect.at(), reservation.actor, reservation.counter)?;
        }
        let mut next_manifest = manifest;
        next_manifest.advance()?;
        self.merge_manifest_write(&next_manifest)?;
        Ok(next_manifest)
    }
}

/// An intent applied: the effect it recorded, if it changed the field, the manifest it left, the
/// field it extended, and the `_id` each item it inserted was assigned, by its place in the value.
type Applied = (
    Option<crate::types::MergeEffectRecord>,
    crate::types::MergeFieldManifest,
    MergeField,
    Vec<(Vec<crate::types::PathStep>, String)>,
);

/// Whether `request` is a mutation's write, which the device authors once.
const fn written(request: &crate::types::MergeRepositoryIntent) -> bool {
    matches!(
        request.intent,
        crate::types::MergeRepositoryIntentKind::Operation(_)
            | crate::types::MergeRepositoryIntentKind::SeededOperation { .. }
    )
}
