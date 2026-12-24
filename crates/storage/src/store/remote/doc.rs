use super::super::{
    AuthoritativeRow, FxHashSet, IdMap, IdMappingContent, Ident, MapEntry, ProjectionRemoteIdMap,
    RemoteMember, RowHead, StorageError, Txn,
};
use crate::types::{Birth, HeldRow};
use std::borrow::Cow;

use super::adopt::Delivered;
use super::{Deletion, Found, Located};

/// docs/spec/storage/ids.md, First
#[derive(Clone, Copy)]
pub(super) enum Lineage<'a> {
    Settled(Option<&'a str>),
    Stated(Option<&'a str>),
}

type Projected = Option<(IdMap, Option<RowHead>)>;

impl Txn<'_> {
    pub(in super::super) fn remote_doc_base_write(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        existing: Option<&RowHead>,
        from: Delivered<'_>,
        ids: &mut super::Ids,
    ) -> Result<RowHead, StorageError> {
        let mut record = Cow::Borrowed(record);
        self.localize(&mut record, None, ids)?;
        let logical_clock = record.clock(existing);
        let head = RowHead {
            table: record.table.clone(),
            local_document_id: local_id.to_owned(),
            current_rev_id: existing
                .map_or_else(|| "main".to_owned(), |state| state.current_rev_id.clone()),
            server_document_id: record.server_document_id.clone(),
            held: match from {
                Delivered::Settled(_) => existing.is_some_and(|state| {
                    state.held && state.server_base.as_deref() == Some(record.plain_hash.as_str())
                }),
                Delivered::Page | Delivered::Adopted => existing.is_none_or(|state| {
                    state.held && state.server_base.as_deref() == Some(record.plain_hash.as_str())
                }),
            },
            birth: match existing {
                Some(state) if record.row.is_some() => from.birth(&record, local_id, state.birth),
                _ => from.birth(&record, local_id, Birth::Elsewhere),
            },
            server_base: Some(record.plain_hash.clone()),
            logical_clock,
            updated_time: record.received_time,
        };
        self.remote_doc_write(&head)?;
        self.origin_remote_projection_write(&head, record.row.as_ref())?;
        Ok(head)
    }

    pub(in super::super) fn remote_doc_write(&self, state: &RowHead) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_write(&identity, state))
    }

    pub(in super::super) fn remote_doc_read(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_read(&identity, table, local_document_id))
    }

    pub(in super::super) fn remote_doc_has(
        &self,
        table: &str,
        local_document_id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self.remote_doc_read(table, local_document_id)?.is_some())
    }

    /// docs/spec/sync/pages.yaml, Release, Dropped
    pub(super) fn remote_listed(&self, member: &RemoteMember) -> Result<(), StorageError> {
        self.remote_listed_in(member, &Located::default())
    }

    /// docs/spec/sync/pages.yaml, Release, Dropped; docs/spec/storage/ids.md, First
    pub(super) fn remote_listed_in(
        &self,
        member: &RemoteMember,
        located: &Located,
    ) -> Result<(), StorageError> {
        let head = match located.get(member) {
            Some(standing) if !standing.head().birth.holds() => None,
            Some(standing) => {
                self.remote_doc_read(&member.table, &standing.head().local_document_id)?
            }
            None => self.remote_projection_read(&member.table, &member.server_document_id)?,
        };
        if let Some(mut head) = head
            && head.birth.holds()
        {
            head.birth = Birth::Elsewhere;
            self.remote_doc_write(&head)?;
        }
        Ok(())
    }

    pub(in super::super) fn remote_projection_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<RowHead>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_by_server(&identity, table, server_document_id))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn remote_head_held(
        &self,
        held: &HeldRow<'_>,
        found: &Found,
    ) -> Result<bool, StorageError> {
        let hosted = found
            .mapping
            .as_ref()
            .is_some_and(|mapping| mapping.mapping.hosted().is_some());
        let Some(standing) = found.head.as_ref().filter(|head| {
            hosted && head.held && head.server_base.as_deref() == Some(held.plain_hash)
        }) else {
            return Ok(false);
        };
        Ok(!held.live
            || self.doc_has(held.table, &standing.local_document_id)?
                && !self.room_rowed(held.table, &standing.local_document_id)?)
    }

    /// docs/spec/fields/lineage.yaml, Inline; docs/spec/sync/pages.yaml, Unchanged
    pub(super) fn remote_pairs_held(
        &self,
        record: &AuthoritativeRow,
        local_id: &str,
        ids: &mut super::Ids,
    ) -> Result<bool, StorageError> {
        if self.store().runtime(&record.table)?.walk.is_none() {
            return Ok(true);
        }
        #[cfg(feature = "counters")]
        let hosted = crate::HOSTED.load(std::sync::atomic::Ordering::Relaxed);
        let mut bound = Cow::Borrowed(record);
        self.localize(&mut bound, None, ids)?;
        let Some(row) = bound.row.as_ref() else {
            return Ok(true);
        };
        let unread = |refusal| StorageError::unread("a page's row", &refusal);
        let (value::Value::Object(mut row), Some((value::Value::Object(mut held), _))) = (
            row.value().map_err(unread)?,
            self.origin_answered_row(&record.table, local_id)?,
        ) else {
            return Ok(false);
        };
        for system in ["_id", "_creationTime"] {
            row.remove(system);
            held.remove(system);
        }
        let same = row == held;
        #[cfg(feature = "counters")]
        {
            use std::sync::atomic::Ordering::Relaxed;
            let [rows, otherwise, reads, decodes] = &crate::HELD_COMPARED;
            rows.fetch_add(1, Relaxed);
            otherwise.fetch_add(u64::from(!same), Relaxed);
            reads.fetch_add(crate::HOSTED.load(Relaxed) - hosted, Relaxed);
            decodes.fetch_add(2, Relaxed);
        }
        Ok(same)
    }

    pub(super) fn deletion(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Deletion, StorageError> {
        self.deletion_of(table, self.id_hosted(table, server_document_id)?.as_ref())
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn deletion_of(
        &self,
        table: &str,
        mapping: Option<&IdMap>,
    ) -> Result<Deletion, StorageError> {
        Ok(match mapping {
            Some(IdMap {
                mapping: IdMappingContent::Deleted { .. },
                local_id,
                ..
            }) => {
                if self.row_has_pending_edit(table, local_id)? {
                    Deletion::Unsettled
                } else {
                    Deletion::Settled
                }
            }
            _ => Deletion::None,
        })
    }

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

    pub(in super::super) fn projection_map_remote_id(
        &self,
        table: &str,
        server_document_id: &str,
        proposed_local_document_id: Option<&str>,
        now_ms: i64,
        at: Option<i64>,
    ) -> Result<ProjectionRemoteIdMap, StorageError> {
        let found = self.id_hosted_headed(table, server_document_id)?;
        let mut mapped = self.projection_map_held(
            (table, server_document_id),
            Lineage::Settled(proposed_local_document_id),
            (now_ms, at),
            found,
        )?;
        if let MapEntry::Unfiled(mapping) = &mapped.filing {
            self.id_write(mapping)?;
            mapped.filing = MapEntry::Filed;
        }
        Ok(mapped)
    }

    /// docs/spec/storage/ids.md, First
    fn lineage_free<'a>(
        &self,
        (table, hosted): (&str, &str),
        lineage: Lineage<'a>,
        mapped: Option<&str>,
    ) -> Result<(Option<&'a str>, Option<Projected>), StorageError> {
        let (Lineage::Settled(proposed) | Lineage::Stated(proposed)) = lineage;
        let Some(id) =
            proposed.filter(|id| crate::types::LocalDocumentId::decode(table, id).is_some())
        else {
            return Ok((None, None));
        };
        if mapped.is_some_and(|mapped| mapped != hosted) || value::Minted::decode(id).is_none() {
            return Ok((Some(id), None));
        }
        let found = self.id_projected(table, id)?;
        let taken = matches!(lineage, Lineage::Stated(_))
            && (found.as_ref())
                .is_some_and(|(held, _)| held.mapping.hosted().is_some_and(|held| held != hosted));
        Ok(if taken {
            (None, None)
        } else {
            (Some(id), Some(found))
        })
    }

    /// docs/spec/storage/ids.md, First
    pub(super) fn projection_map_held(
        &self,
        (table, server_document_id): (&str, &str),
        lineage: Lineage<'_>,
        (now_ms, at): (i64, Option<i64>),
        found: Found,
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
            lineage,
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
            let identity = self.identity_key.read();
            self.driver
                .keys(&mut |keys| keys.id_mapping_delete(&identity, table, stale_document_id))?;
        }
        // docs/spec/storage/ids.md, Settled
        let (own, head) = if value::Minted::decode(&local_id).is_some() {
            let found = match projected {
                Some(found) => found,
                None => self.id_projected(table, &local_id)?,
            };
            let (own, head) = found.unzip();
            (Some(own), head.flatten())
        } else {
            (None, found.head)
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
            hosted,
            filing,
            head,
        })
    }
}
