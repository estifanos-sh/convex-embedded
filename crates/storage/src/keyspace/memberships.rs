//! Which rows each subscription holds: `[Memberships][identity][subscription][table][server id]`
//! → the range the row was read under, and `[MembershipsByRow][identity][table][server id]
//! [subscription]` → empty, so a row finds the subscriptions holding it. A subscription is a
//! packed field ([`Key::packed`]): a page's is its digest's bytes.

use super::key::Key;
use super::record::Record;
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::RemoteMember;

/// The range a membership was read under.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Range<'a> {
    pub(crate) lower: Option<&'a str>,
    pub(crate) upper: Option<&'a str>,
    pub(crate) order: Option<&'a str>,
}

impl Keys<'_> {
    fn membership_key(
        &self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<Key, StorageError> {
        let key = self
            .scoped(Table::Memberships, identity)?
            .packed(subscription);
        Ok(self
            .table_named(key, &member.table)?
            .packed(&member.server_document_id))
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
        range: Range<'_>,
    ) -> Result<(), StorageError> {
        let key = self
            .membership_key(identity, subscription, member)?
            .into_bytes();
        let record = Record::default()
            .opt_text(range.lower)
            .opt_text(range.upper)
            .opt_text(range.order);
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
