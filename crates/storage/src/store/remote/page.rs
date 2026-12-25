use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, FxHashSet, Ident, RemoteMember, RemotePageWrite,
    RemotePageWriteResult, ResultEntry, StorageError, Txn,
};
use crate::keyspace::memberships::PageNames;
use crate::types::{HeldRow, Membership, RecordOrder, RowKey};
use std::borrow::Cow;

use super::super::revision::REVISIONS;
use super::adopt::{Delivered, Fresh, Match};
use super::{Deletion, Ids, Located, Membered, PartsDisclosure, Resolved, ResultDisclosure, Stood};

/// docs/spec/sync/pages.yaml, Unchanged
#[derive(Default)]
struct PageRows<'a> {
    /// docs/spec/storage/ids.md, First
    fresh: Vec<Fresh<'a>>,
    kept: Vec<&'a AuthoritativeRow>,
    landed: Vec<RowKey>,
    located: Located,
}

impl Txn<'_> {
    pub(in super::super) fn validate_remote_pull(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        let named = match &pull.members {
            Membership::Whole(members) => &**members,
            Membership::Changed { .. } => &[],
        };
        for member in named {
            self.store().replicated_def(&member.table)?;
            if !members.insert((&*member.table, &*member.id)) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
            }
        }
        if let Membership::Changed { .. } = &pull.members {
            let removed = std::mem::take(&mut members);
            for projection in &pull.projections {
                let row = (
                    projection.table.as_str(),
                    projection.server_document_id.as_str(),
                );
                if removed.contains(&row) {
                    return Err(StorageError::Unsatisfiable(
                        "remote pull carries a row it removes".to_owned(),
                    ));
                }
                members.insert(row);
            }
        }

        let mut projections = FxHashSet::default();
        for projection in &pull.projections {
            self.store().replicated_def(&projection.table)?;
            if projection.row.is_none() {
                return Err(StorageError::Unsatisfiable(
                    "complete remote pull pages cannot contain projection tombstones".to_owned(),
                ));
            }
            if !projections.insert((
                projection.table.as_str(),
                projection.server_document_id.as_str(),
            )) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains a duplicate authoritative projection".to_owned(),
                ));
            }
        }
        let outside = projections
            .iter()
            .filter(|projection| !members.contains(*projection))
            .collect::<Vec<_>>();
        let disclosed = if outside.is_empty() {
            FxHashSet::default()
        } else {
            pull.results
                .iter()
                .flat_map(ResultEntry::disclosed)
                .collect::<FxHashSet<_>>()
        };
        if !outside.iter().all(|(table, id)| {
            disclosed.contains(&RemoteMember {
                table: (*table).to_owned(),
                server_document_id: (*id).to_owned(),
            })
        }) {
            return Err(StorageError::Unsatisfiable(
                "remote pull projections must belong to complete membership".to_owned(),
            ));
        }

        let mut files = FxHashSet::default();
        for file in &pull.files {
            if file.storage_id.is_empty() || !files.insert(file.storage_id.as_str()) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull contains an invalid or duplicate file".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    fn remote_page_rewritten(
        &self,
        subscription: &str,
        fresh: &[Fresh<'_>],
    ) -> Result<Vec<(String, [u8; 8])>, StorageError> {
        let mut unprinted = Vec::new();
        if fresh.is_empty() {
            return Ok(unprinted);
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let own = keys.membership_page(&identity, subscription)?;
            let mut names = PageNames::default();
            for (record, found) in fresh {
                let row = (record.table.as_str(), record.server_document_id.as_str());
                // docs/spec/storage/layout.md, Memberships
                if found.mapping.is_none() {
                    continue;
                }
                let told = (&mut names, &mut unprinted);
                keys.membership_row_unprint(&identity, row, (own, &|_| true), told)?;
            }
            Ok(())
        })?;
        Ok(unprinted)
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(in super::super) fn remote_row_unprint(
        &self,
        table: &str,
        local_id: &str,
        unprinted: &mut Vec<(String, [u8; 8])>,
    ) -> Result<(), StorageError> {
        let mapping = self.id_read(table, local_id)?;
        let hosted = mapping
            .as_ref()
            .and_then(|mapping| mapping.convex_id())
            .unwrap_or(local_id);
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let row = (table, hosted);
            let told = (&mut PageNames::default(), &mut *unprinted);
            keys.membership_row_unprint(&identity, row, (None, &|_| true), told)
        })
    }

    /// docs/spec/sync/pages.yaml, Unchanged, Untaken
    fn remote_page_rows<'a>(
        &self,
        projections: &'a [AuthoritativeRow],
        ids: &mut Ids,
    ) -> Result<Option<PageRows<'a>>, StorageError> {
        let mut rows = PageRows::default();
        for record in projections {
            let held = HeldRow {
                table: &record.table,
                server_document_id: &record.server_document_id,
                plain_hash: &record.plain_hash,
                live: record.row.is_some(),
            };
            Ident::decode(held.table)?;
            // docs/spec/storage/ids.md, First
            let found = self.id_hosted_headed(&record.table, &record.server_document_id)?;
            if self.remote_head_held(&held, &found)?
                && found
                    .head
                    .as_ref()
                    .filter(|_| held.live)
                    .map_or(Ok(true), |head| {
                        self.remote_pairs_held(record, &head.local_document_id, ids)
                    })?
            {
                let filing = found
                    .mapping
                    .as_ref()
                    .map_or(Resolved::Unmapped, |mapping| {
                        Resolved::Local(mapping.local_id.clone())
                    });
                ids.file(held.table, held.server_document_id, filing);
                if let Some(head) = found.head.filter(|_| held.live) {
                    rows.landed.push(RowKey {
                        table: record.table.clone(),
                        document_id: head.local_document_id.clone(),
                    });
                    rows.located.insert(
                        RemoteMember {
                            table: record.table.clone(),
                            server_document_id: record.server_document_id.clone(),
                        },
                        Stood::Kept(head),
                    );
                }
                rows.kept.push(record);
                continue;
            }
            // docs/spec/sync/pages.yaml, Untaken; docs/spec/mutations/replay.yaml, Based
            if held.live
                && self.deletion_of(&record.table, found.mapping.as_ref())? == Deletion::Settled
            {
                return Ok(None);
            }
            rows.fresh.push((Cow::Borrowed(record), found));
        }
        Ok(Some(rows))
    }

    pub(in super::super) fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
        part: Option<(&str, &str)>,
        whole: bool,
    ) -> Result<RemotePageWriteResult, StorageError> {
        let results = &pull.results;
        let projections = &pull.projections;
        let mut dropped = Vec::new();
        // docs/spec/sync/pages.yaml, Release
        let carried = projections
            .iter()
            .map(|record| (record.table.clone(), record.server_document_id.clone()))
            .collect::<Vec<_>>();
        let mut ids = Ids::default();
        let Some(PageRows {
            fresh,
            kept,
            landed,
            mut located,
        }) = self.remote_page_rows(projections, &mut ids)?
        else {
            return Ok(RemotePageWriteResult {
                stale: true,
                ..RemotePageWriteResult::default()
            });
        };
        if let (false, Some(ts)) = (fresh.is_empty(), pull.observed) {
            self.commit_ts_observe(ts)?;
        }
        let unprinted = self.remote_page_rewritten(&pull.subscription, &fresh)?;
        let paired = self.remote_page_lineages(&fresh)?;
        self.hosted_numbers_note(fresh.iter().map(|(record, _)| &**record))?;
        let mut projection = self.remote_doc_located(
            &mut fresh
                .into_iter()
                .map(|(record, found)| Ok((record, Match::Found(found)))),
            Delivered::Page,
            Some(&mut located),
            &mut ids,
        )?;
        projection.unprinted = unprinted;
        self.origin_units_land(&pull.landed, &ids)?;

        let PartsDisclosure {
            replacing,
            retained,
            released,
        } = self.remote_result_disclosure(results, &mut dropped, whole)?;
        let disclosure = ResultDisclosure {
            released,
            retained,
            replacing: &replacing,
        };
        let Membered {
            deleted: projection_deleted,
            entered,
            unlisted,
        } = self.membership_snapshot_write(
            &pull.subscription,
            (!pull.kept).then_some(&pull.members),
            (pull.stands, pull.read_at),
            (&disclosure, &located),
            &mut projection,
        )?;
        let unmapped = self.remote_page_disclosure_verify(&carried, &entered, &located)?;
        if !unmapped.is_empty() {
            self.remote_page_adopt(&carried, kept, &unmapped, (&mut projection, &mut ids))?;
        }
        // docs/spec/storage/layout.md, Parts
        let (mut files, downloads) = match part.filter(|_| !pull.kept) {
            Some(part) => self.remote_files_write(part, &pull.files, pull.received_time)?,
            None => (Vec::new(), false),
        };
        self.remote_page_grants(pull, &located)?;
        let members = (!pull.kept).then_some((pull.subscription.as_str(), &pull.members));
        let result_changed =
            self.remote_results_write(results, (&dropped, &mut files), pull.read_at, members)?;
        let mut written = RemotePageWriteResult {
            projection,
            projection_deleted,
            result_changed,
            stale: false,
            files,
            downloads,
            fed: Vec::new(),
            tailed: Vec::new(),
            flipped: Vec::new(),
            filed: Vec::new(),
            paired,
            unlisted,
            landed,
            named: self.fields_named(&pull.carried, &ids)?,
        };
        self.fields_page_tails(&pull.tails, &mut written)?;
        Ok(written)
    }

    /// docs/spec/storage/ids.md, First; docs/spec/runtime/dispatch.yaml, Localized
    fn remote_page_lineages(&self, records: &[Fresh<'_>]) -> Result<Vec<String>, StorageError> {
        let mut paired = Vec::new();
        for (record, found) in records {
            let (table, hosted) = (record.table.as_str(), record.server_document_id.as_str());
            let Some(lineage) = record
                .local_document_id
                .as_deref()
                .filter(|lineage| *lineage != hosted)
                .filter(|lineage| crate::types::LocalDocumentId::decode(table, lineage).is_some())
            else {
                continue;
            };
            if found.mapping.is_some() {
                continue;
            }
            if self.id_read(table, lineage)?.is_none() {
                let identity = self.identity_key.read();
                self.driver
                    .keys(&mut |keys| keys.lineage_write(&identity, table, hosted, lineage))?;
            }
            paired.push(hosted.to_owned());
        }
        Ok(paired)
    }

    pub(super) fn remote_page_grants(
        &self,
        pull: &RemotePageWrite,
        located: &Located,
    ) -> Result<(), StorageError> {
        for holding in pull.holdings.iter().filter(|held| !held.grants.is_empty()) {
            let member = &holding.member;
            let (table, grants) = (member.table.as_str(), holding.grants.as_slice());
            // docs/spec/storage/ids.md, First
            match located.get(member) {
                Some(Stood::Landed(head)) => {
                    self.fields_grants(table, &head.local_document_id, grants)?;
                }
                Some(Stood::Edited(head)) => {
                    self.fields_kept_grants(
                        (table, &head.local_document_id),
                        head.server_base.as_deref(),
                        grants,
                    )?;
                }
                Some(Stood::Kept(head)) => {
                    self.fields_page_grants(table, &head.local_document_id, grants)?;
                }
                None => {
                    if let Some(row) = self.id_hosted(table, &member.server_document_id)? {
                        self.fields_page_grants(table, &row.local_id, grants)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// docs/spec/storage/layout.md, Parts
    pub(super) fn remote_result_disclosure(
        &self,
        results: &[ResultEntry],
        dropped: &mut Vec<(String, String)>,
        whole: bool,
    ) -> Result<PartsDisclosure, StorageError> {
        // docs/spec/storage/layout.md, Parts
        let identity = self.identity_key.read();
        let keys = results
            .iter()
            .map(|entry| entry.key.as_str())
            .collect::<FxHashSet<_>>();
        for key in keys {
            for position in self
                .driver
                .keys(&mut |keys| keys.results_left(&identity, key))?
            {
                if !results
                    .iter()
                    .any(|entry| entry.key == key && entry.position == position)
                {
                    dropped.push((key.to_owned(), position));
                }
            }
        }
        if whole {
            for entry in results {
                for position in self
                    .driver
                    .keys(&mut |keys| keys.result_positions(&identity, &entry.key))?
                {
                    if position != entry.position {
                        dropped.push((entry.key.clone(), position));
                    }
                }
            }
        }
        // docs/spec/sync/pages.yaml, Unchanged
        let mut changed = Vec::with_capacity(results.len());
        for entry in results {
            if !self.result_unchanged(entry)? {
                changed.push(entry);
            }
        }
        let retained = changed
            .iter()
            .flat_map(|entry| entry.disclosed())
            .collect::<FxHashSet<_>>();
        let mut previous = FxHashSet::default();
        let mut replacing = Vec::with_capacity(changed.len() + dropped.len());
        for (key, position) in changed
            .iter()
            .map(|entry| (entry.key.as_str(), entry.position.as_str()))
            .chain(
                dropped
                    .iter()
                    .map(|(key, position)| (key.as_str(), position.as_str())),
            )
        {
            if let Some((part, disclosed)) = self.result_part_disclosed(key, position)? {
                replacing.push(part);
                previous.extend(disclosed);
            }
        }

        let released = previous.difference(&retained).cloned().collect();
        Ok(PartsDisclosure {
            replacing,
            retained,
            released,
        })
    }

    pub(super) fn remote_results_write(
        &self,
        results: &[ResultEntry],
        (dropped, files): (&[(String, String)], &mut Vec<String>),
        landed: Option<i64>,
        members: Option<(&str, &Membership)>,
    ) -> Result<Option<String>, StorageError> {
        let mut changed = None;
        for entry in results {
            if self.result_write(entry, landed, members)? {
                changed = Some(entry.key.clone());
            }
        }
        for (key, position) in dropped {
            if let Some(left) = self.result_part_delete(key, position)? {
                changed = Some(key.clone());
                files.extend(left);
            }
        }
        Ok(changed)
    }

    /// docs/spec/sync/pages.yaml, Adopt
    pub(super) fn remote_page_adopt(
        &self,
        carried: &[(String, String)],
        kept: Vec<&AuthoritativeRow>,
        unmapped: &[RemoteMember],
        (projection, ids): (&mut AuthoritativeApplyResult, &mut Ids),
    ) -> Result<(), StorageError> {
        let adopting = kept
            .into_iter()
            .filter(|record| {
                unmapped.iter().any(|member| {
                    member.table == record.table
                        && member.server_document_id == record.server_document_id
                })
            })
            .map(Cow::Borrowed)
            .collect::<Vec<_>>();
        let adopted = self.remote_doc_page_write(adopting, Delivered::Adopted, ids)?;
        projection.committed.extend(adopted.committed);
        projection.reroots.extend(adopted.reroots);
        match self
            .remote_page_disclosure_verify(carried, unmapped, &Located::default())?
            .into_iter()
            .next()
        {
            Some(member) => Err(StorageError::Desync {
                table: member.table,
                row_id: member.server_document_id,
                lacks: "id mapping",
            }),
            None => Ok(()),
        }
    }

    // docs/spec/sync/peers.yaml, Switched
    pub(in super::super) fn remote_page_disclosure_verify(
        &self,
        carried: &[(String, String)],
        entered: &[RemoteMember],
        located: &Located,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let disclosed = entered
            .iter()
            .map(|member| (&member.table, &member.server_document_id))
            .chain(carried.iter().map(|(table, id)| (table, id)));
        let mut verified = FxHashSet::default();
        let mut unmapped = Vec::new();
        for (table, server_document_id) in disclosed {
            if !verified.insert((table, server_document_id)) {
                continue;
            }
            let desync = |lacks| StorageError::Desync {
                table: table.clone(),
                row_id: server_document_id.clone(),
                lacks,
            };
            // docs/spec/sync/pages.yaml, Unchanged
            if located.contains_key(&RemoteMember {
                table: table.clone(),
                server_document_id: server_document_id.clone(),
            }) {
                continue;
            }
            let Some(local_id) = self.local_id_for_server(table, server_document_id)? else {
                if self.deletion(table, server_document_id)? == Deletion::Unsettled {
                    continue;
                }
                unmapped.push(RemoteMember {
                    table: table.clone(),
                    server_document_id: server_document_id.clone(),
                });
                continue;
            };
            if !self.remote_doc_has(table, &local_id)? {
                return Err(desync("projection head"));
            }
            if !self.doc_has(table, &local_id)? && !self.row_has_pending_edit(table, &local_id)? {
                return Err(desync("document or pending edit"));
            }
        }
        Ok(unmapped)
    }

    pub(in super::super) fn remote_settle_applied(
        &self,
        projections: &[AuthoritativeRow],
        born: &FxHashSet<(&str, &str)>,
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        let mut ids = Ids::default();
        // docs/spec/sync/push.yaml, Answered
        let mut settled = Vec::new();
        let mut cleared = Vec::new();
        // docs/spec/storage/ids.md, First
        let mut mapped = Vec::with_capacity(projections.len());
        for projection in projections {
            self.store().def(&projection.table)?;
            mapped.push(self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                projection.received_time,
                projection.logical_clock,
            )?);
        }
        for (projection, mapping) in projections.iter().zip(mapped) {
            let local_id = mapping.local_id.clone();
            ids.file(
                &projection.table,
                &projection.server_document_id,
                Resolved::Local(local_id.clone()),
            );
            if self
                .dirty_updated(&projection.table, &local_id)?
                .is_some_and(|updated| updated != expected_commit_seq)
            {
                self.remote_doc_base_write(
                    projection,
                    &local_id,
                    mapping.head.as_ref(),
                    Delivered::Settled(born),
                    &mut ids,
                )?;
                continue;
            }
            if self.row_has_pending_edit(&projection.table, &local_id)? {
                self.clear_pending_row(&projection.table, &local_id)?;
                cleared.push((projection.table.as_str(), local_id.clone()));
                let existing = self.remote_doc_read(&projection.table, &local_id)?;
                if existing.is_some()
                    && !matches!(projection.order(existing.as_ref()), RecordOrder::Adopt)
                {
                    let accepted = self.origin_accepted_row(&projection.table, &local_id)?;
                    settled.push((
                        projection.table.clone(),
                        local_id,
                        projection.received_time,
                        accepted,
                    ));
                }
            }
            applicable.push((projection, mapping));
        }
        let mut result = self.remote_doc_located(
            &mut applicable.into_iter().map(|(projection, mapping)| {
                let matched = if mapping.stands(&projection.server_document_id)
                    && projection.table != REVISIONS
                {
                    Match::Mapped(mapping)
                } else {
                    Match::Found(
                        self.id_hosted_headed(&projection.table, &projection.server_document_id)?,
                    )
                };
                Ok((Cow::Borrowed(projection), matched))
            }),
            Delivered::Settled(born),
            None,
            &mut ids,
        )?;
        for (table, local_id, now_ms, accepted) in settled {
            let accepted = if self.remote_doc_read(&table, &local_id)?.is_some() {
                accepted
            } else {
                None
            };
            result
                .committed
                .extend(self.adopt_accepted_row(&table, &local_id, accepted, now_ms, false)?);
        }
        for (table, local_id) in cleared {
            self.fields_kept_apply(table, &local_id)?;
        }
        Ok(result)
    }
}
