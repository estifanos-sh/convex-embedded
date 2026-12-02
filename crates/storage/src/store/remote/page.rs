//! A pulled page: its writes, grants and disclosure.

use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, FxHashSet, RemoteMember, RemotePageWrite,
    RemotePageWriteResult, ResultEntry, StorageError, Txn,
};
use crate::types::{HeldRow, Membership, RecordOrder};
use std::borrow::Cow;

use super::adopt::Delivered;
use super::{Deletion, Membered, PartsDisclosure, ResultDisclosure};

impl Txn<'_> {
    pub(in super::super) fn validate_remote_pull(
        &self,
        pull: &RemotePageWrite,
    ) -> Result<(), StorageError> {
        let mut members = FxHashSet::default();
        let named = match &pull.members {
            Membership::Whole(members)
            | Membership::Changed {
                removed: members, ..
            } => members,
        };
        for member in named {
            self.store().replicated_def(&member.table)?;
            if !members.insert((member.table.as_str(), member.server_document_id.as_str())) {
                return Err(StorageError::Unsatisfiable(
                    "remote pull membership contains a duplicate row".to_owned(),
                ));
            }
        }
        for member in &pull.withheld {
            self.store().replicated_def(&member.table)?;
        }
        if let Membership::Changed { .. } = &pull.members {
            // A `rows` answer names as members exactly the rows it carries, and none it removes.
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
        let disclosed = pull
            .results
            .iter()
            .flat_map(ResultEntry::disclosed)
            .collect::<FxHashSet<_>>();
        let disclosed = disclosed
            .iter()
            .map(|member| (member.table.as_str(), member.server_document_id.as_str()))
            .chain(members.iter().copied())
            .collect::<FxHashSet<_>>();
        if !projections.is_subset(&disclosed) {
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

    /// Writes `pull`, whose result parts its owner hands over apart, so they move into the store
    /// instead of being copied. A write of no held page (`whole`) carries a result no page holds,
    /// which replaces every part its key held.
    pub(in super::super) fn remote_page_write(
        &self,
        pull: &RemotePageWrite,
        projections: Vec<AuthoritativeRow>,
        results: &[ResultEntry],
        whole: bool,
    ) -> Result<RemotePageWriteResult, StorageError> {
        let mut dropped = Vec::new();
        // Whether the store already holds a carried row is judged here, in the page's own
        // transaction: a write that committed after the page was prepared may have released it.
        // The rows the page carries, by hosted id, before they move into the writes.
        let carried = projections
            .iter()
            .map(|record| (record.table.clone(), record.server_document_id.clone()))
            .collect::<Vec<_>>();
        let mut fresh = Vec::new();
        let mut kept = Vec::new();
        for record in projections {
            let held = HeldRow {
                table: &record.table,
                server_document_id: &record.server_document_id,
                plain_hash: &record.plain_hash,
                live: record.row.is_some(),
            };
            if self.remote_projection_held(&held)? {
                kept.push(record);
                continue;
            }
            // Ids are never reused, so a row the deployment told this replica it deleted, named
            // live, is an answer read before that delete (docs/spec/sync/pages.yaml, Untaken); one
            // still pending stands over it (docs/spec/mutations/replay.yaml, Based).
            if held.live
                && self.deletion(&record.table, &record.server_document_id)? == Deletion::Settled
            {
                return Ok(RemotePageWriteResult {
                    projection: AuthoritativeApplyResult::default(),
                    projection_deleted: 0,
                    result_changed: None,
                    stale: true,
                    files: Vec::new(),
                    downloads: false,
                    fed: Vec::new(),
                    tailed: Vec::new(),
                    flipped: Vec::new(),
                    filed: Vec::new(),
                });
            }
            fresh.push(Cow::Owned(record));
        }
        if let (false, Some(ts)) = (fresh.is_empty(), pull.observed) {
            self.commit_ts_observe(ts)?;
        }
        let mut projection = self.remote_doc_page_write(fresh, Delivered::Page)?;
        if let Some(at) = pull.read_at {
            self.hosted_members_note(&pull.withheld, at)?;
        }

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
            exited,
        } = self.membership_snapshot_write(
            &pull.subscription,
            (!pull.kept).then_some((
                &pull.members,
                pull.holdings.as_slice(),
                pull.withheld.as_slice(),
            )),
            (pull.stands, pull.read_at),
            &disclosure,
            &mut projection,
        )?;
        let unmapped = self.remote_page_disclosure_verify(&carried, &entered)?;
        if !unmapped.is_empty() {
            self.remote_page_adopt(&carried, kept, &unmapped, &mut projection)?;
        }
        let (files, downloads) = if pull.kept {
            (Vec::new(), false)
        } else {
            self.remote_files_write(
                &pull.subscription,
                &pull.holdings,
                &exited,
                &pull.files,
                pull.received_time,
            )?
        };
        self.remote_page_grants(pull)?;
        let result_changed = self.remote_results_write(results, &dropped, pull.read_at)?;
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
        };
        self.fields_page_tails(&pull.tails, &mut written)?;
        Ok(written)
    }

    pub(super) fn remote_page_grants(&self, pull: &RemotePageWrite) -> Result<(), StorageError> {
        for holding in pull.holdings.iter().filter(|held| !held.grants.is_empty()) {
            let member = &holding.member;
            if let Some(row) = self.id_hosted(&member.table, &member.server_document_id)? {
                self.fields_page_grants(&member.table, &row.local_id, &holding.grants)?;
            }
        }
        Ok(())
    }

    /// What the result parts a page write lands and drops disclose, before and after: the parts
    /// they replace, the rows the new parts keep, and the rows only the old ones named. A write of
    /// no held page (`whole`) drops every other part of its result's key too.
    pub(super) fn remote_result_disclosure(
        &self,
        results: &[ResultEntry],
        dropped: &mut Vec<(String, String)>,
        whole: bool,
    ) -> Result<PartsDisclosure, StorageError> {
        // A part whose page left stays until the next write of its result: this one, which
        // replaces it or drops it, so a reopened entry's result never shrinks before it grows.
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
        let retained = results
            .iter()
            .flat_map(ResultEntry::disclosed)
            .collect::<FxHashSet<_>>();
        let mut previous = FxHashSet::default();
        let mut replacing = Vec::with_capacity(results.len() + dropped.len());
        for (key, position) in results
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

    /// Writes the result parts a page write lands at `landed` and deletes those it drops; the key
    /// of a result that changed.
    pub(super) fn remote_results_write(
        &self,
        results: &[ResultEntry],
        dropped: &[(String, String)],
        landed: Option<i64>,
    ) -> Result<Option<String>, StorageError> {
        let mut changed = None;
        for entry in results {
            if self.result_write(entry, landed)? {
                changed = Some(entry.key.clone());
            }
        }
        for (key, position) in dropped {
            if self.result_part_delete(key, position)? {
                changed = Some(key.clone());
            }
        }
        Ok(changed)
    }

    /// docs/spec/sync/pages.yaml, Adopt: each disclosed row the store holds under a mapping it
    /// lost, from the row the page carries; one the page does not carry stays a desync.
    pub(super) fn remote_page_adopt(
        &self,
        carried: &[(String, String)],
        kept: Vec<AuthoritativeRow>,
        unmapped: &[RemoteMember],
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        let adopting = kept
            .into_iter()
            .filter(|record| {
                unmapped.iter().any(|member| {
                    member.table == record.table
                        && member.server_document_id == record.server_document_id
                })
            })
            .map(Cow::Owned)
            .collect::<Vec<_>>();
        let adopted = self.remote_doc_page_write(adopting, Delivered::Adopted)?;
        projection.committed.extend(adopted.committed);
        projection.reroots.extend(adopted.reroots);
        match self
            .remote_page_disclosure_verify(carried, unmapped)?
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

    // Every row the page discloses anew must have a live mapping, a projection head, and either a
    // document, a pending local edit or a session's delete over it (docs/spec/sync/peers.yaml,
    // Released): the members that entered and the rows the page carries. A
    // member that stayed was checked when it entered, and a row a membership names keeps its
    // projection, so a page costs what it changed. One prepared point seek per check, not an `IN`
    // list per page. The disclosed rows with no live mapping, but those whose delete is pending,
    // are returned for the caller to adopt.
    pub(in super::super) fn remote_page_disclosure_verify(
        &self,
        carried: &[(String, String)],
        entered: &[RemoteMember],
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
            let Some(local_id) = self.local_id_for_server(table, server_document_id)? else {
                if self.deletion(table, server_document_id)? == Deletion::Pending {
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
            if !self.doc_has(table, &local_id)?
                && !self.row_has_pending_edit(table, &local_id)?
                && !self.session_deleted(table, &local_id)?
            {
                return Err(desync("document, pending edit or session delete"));
            }
        }
        Ok(unmapped)
    }

    pub(in super::super) fn remote_settle_applied(
        &self,
        projections: &[AuthoritativeRow],
        expected_commit_seq: i64,
    ) -> Result<AuthoritativeApplyResult, StorageError> {
        let mut applicable = Vec::with_capacity(projections.len());
        // The rows this mutation's optimistic write still stands on that the settlement's own
        // row does not replace: one a newer pull already answered, or one the deployment's run
        // left as the device last pulled it. Each is written as the deployment holds it, read
        // before the settlement's own row moves its head: a row it knows forgets the base, which
        // alone holds the creation time the deployment gave an insert
        // (docs/spec/sync/push.yaml, Answered).
        let mut settled = Vec::new();
        let mut cleared = Vec::new();
        for projection in projections {
            self.store().def(&projection.table)?;
            let mapping = self.projection_map_remote_id(
                &projection.table,
                &projection.server_document_id,
                projection.local_document_id.as_deref(),
                projection.received_time,
                projection.logical_clock,
            )?;
            let local_id = mapping.local_id;
            if self
                .read_dirty_head(&projection.table, &local_id)?
                .is_some_and(|head| head.updated_commit_seq != expected_commit_seq)
            {
                self.remote_doc_base_write(projection, &local_id)?;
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
            applicable.push(projection);
        }
        let mut result = self.remote_doc_page_write(
            applicable.into_iter().map(Cow::Borrowed).collect(),
            Delivered::Settled,
        )?;
        for (table, local_id, now_ms, accepted) in settled {
            let accepted = if self.remote_doc_read(&table, &local_id)?.is_some() {
                accepted
            } else {
                None
            };
            result
                .committed
                .push(self.adopt_accepted_row(&table, &local_id, accepted, now_ms)?);
        }
        for (table, local_id) in cleared {
            self.fields_kept_apply(table, &local_id)?;
        }
        Ok(result)
    }
}
