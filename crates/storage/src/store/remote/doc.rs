use super::super::{
    FxHashSet, IdMap, IdMappingContent, Ident, MapEntry, ProjectionRemoteIdMap, StorageError, Txn,
};

use super::Found;

impl Txn<'_> {
    pub(in super::super) fn local_id_for_server(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.id_mapping_by_convex(&identity, table, server_document_id))?
            .filter(|mapping| {
                mapping.local_id == server_document_id
                    || crate::types::LocalDocumentId::decode(table, &mapping.local_id).is_some()
            })
            .map(|mapping| mapping.local_id))
    }

    /// docs/spec/storage/ids.md, First
    #[expect(clippy::option_option, reason = "docs/spec/storage/ids.md, First")]
    fn lineage_free<'a>(
        &self,
        (table, hosted): (&str, &str),
        proposed: Option<&'a str>,
        mapped: Option<&str>,
    ) -> Result<(Option<&'a str>, Option<Option<IdMap>>), StorageError> {
        let Some(id) =
            proposed.filter(|id| crate::types::LocalDocumentId::decode(table, id).is_some())
        else {
            return Ok((None, None));
        };
        if mapped.is_some_and(|mapped| mapped != hosted) || value::Minted::decode(id).is_none() {
            return Ok((Some(id), None));
        }
        let found = self.id_read(table, id)?;
        let taken = (found.as_ref())
            .is_some_and(|held| held.mapping.hosted().is_some_and(|held| held != hosted));
        Ok(if taken {
            (None, None)
        } else {
            (Some(id), Some(found))
        })
    }

    /// docs/spec/storage/ids.md, First
    pub(in crate::store) fn projection_map_held(
        &self,
        (table, server_document_id): (&str, &str),
        stated: Option<&str>,
        (now_ms, at): (i64, Option<i64>),
        found: &Found,
    ) -> Result<ProjectionRemoteIdMap, StorageError> {
        let held_mapping = found.mapping.as_ref();
        Ident::decode(table)?;
        if let (Some(at), Some(hosted)) = (at, value::Hosted::decode(server_document_id)) {
            self.hosted_number_note(table, hosted.table, at)?;
        }
        let mapped_local_id = held_mapping.map(|held| held.local_id.clone());
        let mapped_is_deleted = held_mapping
            .is_some_and(|held| matches!(held.mapping, IdMappingContent::Deleted { .. }));
        let (proposed_local_id, projected) = self.lineage_free(
            (table, server_document_id),
            stated,
            mapped_local_id.as_deref(),
        )?;
        let local_id = match (mapped_local_id.as_deref(), proposed_local_id) {
            (Some(mapped), Some(proposed)) if mapped == server_document_id => proposed.to_owned(),
            (Some(mapped), _) => mapped.to_owned(),
            (None, Some(proposed)) => proposed.to_owned(),
            (None, None) => server_document_id.to_owned(),
        };
        let mut stale_document_ids = FxHashSet::default();
        for candidate in [mapped_local_id.as_deref(), proposed_local_id]
            .into_iter()
            .flatten()
        {
            if candidate != local_id {
                stale_document_ids.insert(candidate.to_owned());
            }
        }
        for stale_document_id in &stale_document_ids {
            self.changed.borrow_mut().mapping();
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.id_mapping_delete(&identity, table, stale_document_id))?;
            self.store().printed.lock().renamed(stale_document_id);
        }
        // docs/spec/storage/ids.md, Settled
        let own = if value::Minted::decode(&local_id).is_some() {
            Some(match projected {
                Some(found) => found,
                None => self.id_read(table, &local_id)?,
            })
        } else {
            None
        };
        let placed = own.as_ref().is_some_and(|own| {
            own.as_ref()
                .is_none_or(|own| matches!(own.mapping, IdMappingContent::Placed { .. }))
        });
        let convex_id = server_document_id.to_owned();
        let mapping = match mapped_local_id.as_deref() {
            Some(mapped) if mapped == local_id && mapped_is_deleted => IdMappingContent::Deleted {
                convex_id: Some(convex_id),
            },
            _ if placed => IdMappingContent::Placed { convex_id },
            _ => IdMappingContent::Mapped { convex_id },
        };
        let hosted = mapping.hosted().is_some();
        let filed = match &own {
            Some(own) => own.as_ref(),
            None => held_mapping,
        };
        let stands = stale_document_ids.is_empty()
            && mapped_local_id.as_deref() == Some(local_id.as_str())
            && filed.is_some_and(|filed| filed.mapping == mapping);
        let filing = if stands && hosted {
            MapEntry::Filed
        } else if stands {
            MapEntry::Owed
        } else {
            let mapping = IdMap {
                created_time: now_ms,
                local_id: local_id.clone(),
                mapping,
                table: table.to_owned(),
                updated_time: now_ms,
            };
            if held_mapping.is_none() && own.flatten().is_none() {
                MapEntry::Unfiled(mapping)
            } else {
                self.id_write(&mapping)?;
                if hosted && stale_document_ids.is_empty() {
                    MapEntry::Filed
                } else {
                    MapEntry::Owed
                }
            }
        };
        Ok(ProjectionRemoteIdMap {
            local_id,
            stale_document_ids,
            filing,
        })
    }
}
