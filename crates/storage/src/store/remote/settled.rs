use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitSource, DeleteIn,
    RemoteMember, RowHead, StorageError, Txn, WriteBatch,
};
use crate::keyspace::memberships::PageNames;
use crate::types::Birth;

impl Txn<'_> {
    pub(in super::super) fn remote_doc_id_read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .remote_projection_read(table, server_document_id)?
            .map(|head| head.local_document_id))
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(super) fn remote_settled_write(
        &self,
        projections: &[AuthoritativeRow],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        for projection in projections
            .iter()
            .filter(|projection| projection.row.is_some())
        {
            let Some(at) = projection.logical_clock else {
                continue;
            };
            self.driver.keys(&mut |keys| {
                keys.settled_write(
                    &identity,
                    at,
                    &projection.table,
                    &projection.server_document_id,
                )?;
                Ok(())
            })?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Applied
    pub(in super::super) fn remote_settled_release(
        &self,
        through: i64,
        limit: usize,
        dormant: &dyn Fn(&str) -> bool,
    ) -> Result<(AuthoritativeApplyResult, bool, bool), StorageError> {
        let mut projection = AuthoritativeApplyResult::default();
        let identity = self.identity_key.read();
        let due = self
            .driver
            .keys(&mut |keys| keys.settled_through(&identity, through, limit))?;
        let mut names = PageNames::default();
        for (at, table, hosted) in &due {
            let newer = self.driver.keys(&mut |keys| {
                keys.settled_delete(&identity, *at, table, hosted)?;
                keys.settled_at(&identity, table, hosted)
            })?;
            // docs/spec/sync/pages.yaml, Rejected
            if *at > 0 {
                self.remote_insert_release(table, hosted)?;
            }
            if newer.is_some() {
                continue;
            }
            // docs/spec/sync/peers.yaml, Frame
            if let Some(document_id) = self.remote_doc_id_read(table, hosted)?
                && self.room_stands(table, &document_id)?
            {
                projection.released.push(super::super::RowKey {
                    table: table.clone(),
                    document_id,
                });
            }
            // docs/spec/sync/pages.yaml, Rewritten
            self.driver.keys(&mut |keys| {
                keys.membership_row_unprint(
                    &identity,
                    (table, hosted),
                    (None, dormant),
                    (&mut names, &mut projection.unprinted),
                )
            })?;
            self.remote_settled_member(
                &RemoteMember {
                    table: table.clone(),
                    server_document_id: hosted.clone(),
                },
                &mut projection,
            )?;
        }
        let settled = self.driver.keys(&mut |keys| keys.settled_any(&identity))?;
        let (revisions, awaited) =
            self.rev_release(through, limit.saturating_sub(due.len()), &mut projection)?;
        Ok((
            projection,
            settled || awaited,
            due.len() + revisions >= limit,
        ))
    }

    /// docs/spec/sync/pages.yaml, Release
    pub(in super::super) fn remote_settled_member(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        if !self.membership_row_has_edge(member)? && !self.result_member_disclosed(member, &[])? {
            if self
                .remote_projection_read(&member.table, &member.server_document_id)?
                .is_some_and(|head| head.birth.holds())
            {
                return Ok(());
            }
            self.membership_projection_delete(member, projection)?;
            Ok(())
        } else {
            self.remote_settled_restore(member, projection)
        }
    }

    pub(in super::super) fn remote_settled_written(
        &self,
        tables: &[&str],
        after: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for table in tables {
                if keys.dirty_in(&identity, table)?
                    || keys
                        .settled_newest(&identity, table)?
                        .is_some_and(|at| at > after)
                {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    /// docs/spec/queries/watches.yaml, Upgraded; docs/spec/sync/pages.yaml, Applied
    fn remote_insert_release(&self, table: &str, hosted: &str) -> Result<(), StorageError> {
        match self.remote_projection_read(table, hosted)? {
            Some(head) if head.birth == Birth::Unreleased => self.remote_doc_write(&RowHead {
                birth: Birth::Released,
                ..head
            }),
            _ => Ok(()),
        }
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub(in super::super) fn remote_insert_waits(
        &self,
        table: &str,
        id: &str,
    ) -> Result<bool, StorageError> {
        Ok(self
            .remote_doc_read(table, id)?
            .is_some_and(|head| head.birth == Birth::Unreleased))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(in super::super) fn remote_made(
        &self,
        table: &str,
        id: &str,
    ) -> Result<bool, StorageError> {
        if self.origin_answered_row(table, id)?.is_some() {
            return Ok(false);
        }
        match self.remote_doc_read(table, id)? {
            Some(head) => Ok(head.birth.holds()
                && self
                    .remote_settled_at(table, &head.server_document_id)?
                    .is_some()),
            None => self.row_has_pending_edit(table, id),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(in super::super) fn quiet(&self, table: &str) -> Result<bool, StorageError> {
        if self.rooms_rowed()? {
            return Ok(false);
        }
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            Ok(!keys.dirty_in(&identity, table)? && !keys.settled_in(&identity, table)?)
        })
    }

    pub(in super::super) fn remote_settled_at(
        &self,
        table: &str,
        hosted: &str,
    ) -> Result<Option<i64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.settled_at(&identity, table, hosted))
    }

    pub(in super::super) fn membership_projection_delete(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<bool, StorageError> {
        let Some(local_id) = self.remote_doc_id_read(&member.table, &member.server_document_id)?
        else {
            return Ok(false);
        };
        // docs/spec/sync/pages.yaml, Release, Dropped
        self.remote_listed(member)?;
        if self.row_has_pending_edit(&member.table, &local_id)? {
            self.origin_removed_keep(&member.table, &local_id, false)?;
            self.origin_base_dropped(&member.table, &local_id)?;
            return Ok(false);
        }
        let commit = self.commit(
            &mut WriteBatch {
                deletes: vec![DeleteIn {
                    table: member.table.clone(),
                    id: local_id.clone(),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        self.rev_delete_current(&member.table, &local_id)?;
        self.origin_base_forget(&member.table, &local_id)?;
        self.origin_units_drop(&member.table, &local_id)?;
        if member.server_document_id != local_id {
            self.origin_units_drop(&member.table, &member.server_document_id)?;
        }
        self.fields_row_left(&member.table, &local_id)?;
        projection.committed.push(commit);
        Ok(true)
    }
}
