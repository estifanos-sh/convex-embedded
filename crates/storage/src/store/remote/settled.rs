//! Settled rows: their reads, releases and members.

use super::super::{
    AuthoritativeApplyResult, AuthoritativeRow, CommitOptions, CommitSource, DeleteIn,
    RemoteMember, StorageError, Txn, WriteBatch,
};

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

    /// Records each live row an applied settlement wrote at the deployment's commit time: the
    /// device keeps it only while a held query lists it, so it waits until one does or every held
    /// page has answered after that time without it.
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

    /// Releases the settled rows written at or before `through`, the deployment time every held
    /// page has answered at or after: one a held query lists, or the device's own pending write
    /// still holds, stays; every other leaves the device. The device's own revisions it holds no
    /// hosted id for wait beside them ([`Self::rev_release`]). A release reads at most `limit`
    /// of them; whether any wait still, and whether it read all `limit` (so more may be due
    /// through `through`), are returned beside what it changed.
    pub(in super::super) fn remote_settled_release(
        &self,
        through: i64,
        limit: usize,
    ) -> Result<(AuthoritativeApplyResult, bool, bool), StorageError> {
        let mut projection = AuthoritativeApplyResult::default();
        let identity = self.identity_key.read();
        let due = self
            .driver
            .keys(&mut |keys| keys.settled_through(&identity, through, limit))?;
        for (at, table, hosted) in &due {
            let newer = self.driver.keys(&mut |keys| {
                keys.settled_delete(&identity, *at, table, hosted)?;
                keys.settled_at(&identity, table, hosted)
            })?;
            if newer.is_some() {
                continue;
            }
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

    /// Lets a released row leave the device unless a held query lists it, which it then takes
    /// as the deployment last answered it.
    pub(in super::super) fn remote_settled_member(
        &self,
        member: &RemoteMember,
        projection: &mut AuthoritativeApplyResult,
    ) -> Result<(), StorageError> {
        if !self.membership_row_has_edge(member)? && !self.result_member_disclosed(member, &[])? {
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
                    || keys.settled_after(&identity, table, after)?
                {
                    return Ok(true);
                }
            }
            Ok(false)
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
        // The device's own pending write holds the row whatever pages list it; its settlement
        // queues the row for release.
        if self.row_has_pending_edit(&member.table, &local_id)? {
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
