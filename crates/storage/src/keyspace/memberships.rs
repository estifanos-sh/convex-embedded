//! Which rows each subscription holds: `[Memberships][identity][subscription][table][server id]`
//! → the `fieldRef` of each collaborative field the page discloses of the row (docs/laws/pages.md,
//! Held), and `[MembershipsByRow][identity][table][server id][subscription]` → empty, so a row
//! finds the subscriptions holding it. A subscription and a server id are packed fields
//! ([`Key::packed`]): a page's subscription is its digest's bytes. A page's part of its query's
//! result holds no copy of these: its members are its page's membership.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::RemoteMember;

impl Keys<'_> {
    fn membership_key(
        &self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<Key, StorageError> {
        self.membership_row(
            identity,
            subscription,
            &member.table,
            &member.server_document_id,
        )
    }

    fn membership_row(
        &self,
        identity: &str,
        subscription: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Key, StorageError> {
        let key = self
            .scoped(Table::Memberships, identity)?
            .packed(subscription);
        Ok(self.table_named(key, table)?.packed(server_document_id))
    }

    fn membership_row_key(
        &self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<Key, StorageError> {
        Ok(self
            .tabled(Table::MembershipsByRow, identity, &member.table)?
            .packed(&member.server_document_id)
            .packed(subscription))
    }

    pub(crate) fn membership_write(
        &mut self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
        fields: &[String],
    ) -> Result<(), StorageError> {
        let key = self
            .membership_key(identity, subscription, member)?
            .into_bytes();
        let mut record = Record::default().count(fields.len());
        for field in fields {
            record = record.text(field);
        }
        self.write(key, record.into_bytes());
        let row = self
            .membership_row_key(identity, subscription, member)?
            .into_bytes();
        self.write(row, Vec::new());
        Ok(())
    }

    pub(crate) fn membership_delete(
        &mut self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<(), StorageError> {
        let key = self
            .membership_key(identity, subscription, member)?
            .into_bytes();
        self.delete(key);
        let row = self
            .membership_row_key(identity, subscription, member)?
            .into_bytes();
        self.delete(row);
        Ok(())
    }

    /// Whether `subscription` holds `table`'s row `server_document_id`.
    pub(crate) fn membership_holds(
        &self,
        identity: &str,
        subscription: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<bool, StorageError> {
        let key = self
            .membership_row(identity, subscription, table, server_document_id)?
            .into_bytes();
        self.read_with(&key, &mut |_| {})
    }

    /// The rows `subscription` holds, by table and server id.
    pub(crate) fn memberships(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let prefix = self
            .scoped(Table::Memberships, identity)?
            .packed(subscription);
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(RemoteMember {
                    table: keys.table_of(&mut fields)?,
                    server_document_id: fields.packed()?,
                });
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// The rows `subscription` holds that it discloses a collaborative field of, each with those
    /// fields' `fieldRef`s.
    pub(crate) fn membership_fields(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<(RemoteMember, Vec<String>)>, StorageError> {
        let prefix = self
            .scoped(Table::Memberships, identity)?
            .packed(subscription);
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let mut values = Values::new(value);
                let count = values.count()?;
                if count == 0 {
                    return Ok(true);
                }
                let member = RemoteMember {
                    table: keys.table_of(&mut fields)?,
                    server_document_id: fields.packed()?,
                };
                let refs = (0..count)
                    .map(|_| values.text())
                    .collect::<Result<Vec<_>, _>>()?;
                values.end()?;
                out.push((member, refs));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Every subscription holding a row, in order, one seek each.
    pub(crate) fn membership_subscriptions(
        &mut self,
        identity: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.scoped(Table::Memberships, identity)?;
        let mut out: Vec<String> = Vec::new();
        loop {
            let after = out.last().map(|last| prefix.clone().packed(last).end());
            let mut next = None;
            self.range(
                &prefix,
                after.as_deref(),
                lsm::Order::Asc,
                1,
                &mut |mut fields, _| {
                    next = Some(fields.packed()?);
                    Ok(false)
                },
            )?;
            match next {
                Some(subscription) => out.push(subscription),
                None => return Ok(out),
            }
        }
    }

    /// The subscriptions holding `table`'s row `server_document_id`, in order.
    pub(crate) fn membership_row_subscriptions(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self
            .tabled(Table::MembershipsByRow, identity, table)?
            .packed(server_document_id);
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                out.push(fields.packed()?);
                Ok(true)
            },
        )?;
        Ok(out)
    }
}
