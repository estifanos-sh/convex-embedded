//! Which rows each subscription holds: `[Memberships][identity][page][table][server id]` → the
//! `fieldRef` of each collaborative field the page discloses of the row (docs/spec/fields/feeds.yaml,
//! Durable), then of each it discloses lazily (docs/spec/fields/disclosure.yaml, Absent), and `[MembershipsByRow][identity][table][server id][page]` → empty, so a row finds
//! whether a subscription holds it. A server id is a packed field ([`Key::packed`]); `page` is the
//! subscription's ordinal, which `[Subscriptions][identity][NAMES][subscription]` → the ordinal
//! assigns while the subscription holds a row, from `[Subscriptions][identity][NEXT]` → the next
//! ordinal: a subscription is a 32-byte digest, which every membership would otherwise repeat. A
//! page's part of its query's result holds no copy of these: its members are its page's membership.

use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::RemoteMember;

pub(crate) const NAMES: u8 = 0;

/// A row a page holds, with the `fieldRef`s it discloses of it and those it discloses lazily.
type Disclosing = (RemoteMember, Vec<String>, Vec<String>);
const NEXT: u8 = 1;

#[cold]
#[inline(never)]
fn unnumbered() -> StorageError {
    StorageError::Decode {
        expected: "a subscription's ordinal",
        index: 0,
        got: "a negative ordinal".to_owned(),
    }
}

impl Keys<'_> {
    fn subscription_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::Subscriptions, identity)?
            .tag(NAMES)
            .packed(subscription))
    }

    fn subscription_next_key(&self, identity: &str) -> Result<Key, StorageError> {
        Ok(self.scoped(Table::Subscriptions, identity)?.tag(NEXT))
    }

    /// The ordinal `subscription` holds its rows under, if it holds any.
    pub(crate) fn membership_page(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<u64>, StorageError> {
        let key = self.subscription_key(identity, subscription)?;
        let mut page = None;
        self.read_with(key, &mut |bytes| {
            page = Some(Values::new(bytes).int());
        })?;
        page.transpose()?
            .map(|page| u64::try_from(page).map_err(|_| unnumbered()))
            .transpose()
    }

    /// The ordinal `subscription` holds its rows under, assigning it the next one when it holds
    /// none. Ordinals are never handed out twice, so a freed one names no stale membership.
    pub(crate) fn membership_enter(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<u64, StorageError> {
        if let Some(page) = self.membership_page(identity, subscription)? {
            return Ok(page);
        }
        let next = self.subscription_next_key(identity)?.into_bytes();
        let page = match self.read(&next)? {
            Some(bytes) => Values::new(&bytes).int()?,
            None => 1,
        };
        self.write(next, Record::default().int(page + 1).into_bytes());
        let key = self.subscription_key(identity, subscription)?.into_bytes();
        self.write(key, Record::default().int(page).into_bytes());
        u64::try_from(page).map_err(|_| unnumbered())
    }

    /// Frees the ordinal of `subscription`, whose rows are under `page`, once it holds none.
    pub(crate) fn membership_leave(
        &mut self,
        identity: &str,
        subscription: &str,
        page: u64,
    ) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        if self.held(&prefix)? {
            return Ok(());
        }
        let key = self.subscription_key(identity, subscription)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Hands the rows `from` holds to `to`, which holds none: one entry, since memberships are
    /// keyed by the ordinal it moves.
    pub(crate) fn membership_rename(
        &mut self,
        identity: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let Some(page) = self.membership_page(identity, from)? else {
            return Ok(());
        };
        let page = i64::try_from(page).map_err(|_| unnumbered())?;
        let key = self.subscription_key(identity, from)?.into_bytes();
        self.delete(key);
        let key = self.subscription_key(identity, to)?.into_bytes();
        self.write(key, Record::default().int(page).into_bytes());
        Ok(())
    }

    fn membership_row(
        &self,
        identity: &str,
        page: u64,
        table: &str,
        server_document_id: &str,
    ) -> Result<Key, StorageError> {
        let key = self.scoped(Table::Memberships, identity)?.ordinal(page);
        Ok(self.table_named(key, table)?.packed(server_document_id))
    }

    fn membership_row_key(
        &self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<Key, StorageError> {
        Ok(self
            .tabled(Table::MembershipsByRow, identity, &member.table)?
            .packed(&member.server_document_id)
            .ordinal(page))
    }

    pub(crate) fn membership_write(
        &mut self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
        fields: &[String],
        lazy: &[String],
    ) -> Result<(), StorageError> {
        let key = self
            .membership_row(identity, page, &member.table, &member.server_document_id)?
            .into_bytes();
        let (old, was) = self.membership_listed(&key)?;
        let mut record = Record::default();
        for list in [fields, lazy] {
            record = record.count(list.len());
            for field in list {
                record = record.text(field);
            }
        }
        self.write(key, record.into_bytes());
        self.field_disclosers_moved(identity, page, &old, fields)?;
        self.field_lazy_moved(identity, page, &was, lazy)?;
        let row = self
            .membership_row_key(identity, page, member)?
            .into_bytes();
        self.write(row, Vec::new());
        Ok(())
    }

    pub(crate) fn membership_delete(
        &mut self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<(), StorageError> {
        let key = self
            .membership_row(identity, page, &member.table, &member.server_document_id)?
            .into_bytes();
        let (old, was) = self.membership_listed(&key)?;
        self.delete(key);
        self.field_disclosers_moved(identity, page, &old, &[])?;
        self.field_lazy_moved(identity, page, &was, &[])?;
        let row = self
            .membership_row_key(identity, page, member)?
            .into_bytes();
        self.delete(row);
        Ok(())
    }

    fn membership_listed(&self, key: &[u8]) -> Result<(Vec<String>, Vec<String>), StorageError> {
        let Some(bytes) = self.read(key)? else {
            return Ok((Vec::new(), Vec::new()));
        };
        let mut values = Values::new(&bytes);
        let refs = Self::membership_refs(&mut values)?;
        let lazy = Self::membership_refs(&mut values)?;
        values.end()?;
        Ok((refs, lazy))
    }

    fn membership_refs(values: &mut Values<'_>) -> Result<Vec<String>, StorageError> {
        let count = values.count()?;
        (0..count).map(|_| values.text()).collect()
    }

    /// The `fieldRef`s `subscription` discloses of `member`, and those it discloses lazily: none
    /// when it holds no such row.
    pub(crate) fn membership_disclosed(
        &self,
        identity: &str,
        subscription: &str,
        member: &RemoteMember,
    ) -> Result<(Vec<String>, Vec<String>), StorageError> {
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok((Vec::new(), Vec::new()));
        };
        let key = self
            .membership_row(identity, page, &member.table, &member.server_document_id)?
            .into_bytes();
        self.membership_listed(&key)
    }

    /// Whether the subscription whose rows are under `page` holds `table`'s row
    /// `server_document_id`.
    pub(crate) fn membership_holds(
        &self,
        identity: &str,
        page: u64,
        table: &str,
        server_document_id: &str,
    ) -> Result<bool, StorageError> {
        let key = self
            .membership_row(identity, page, table, server_document_id)?
            .into_bytes();
        self.read_with(&key, &mut |_| {})
    }

    /// The rows `subscription` holds, by table and server id.
    pub(crate) fn memberships(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let mut out = Vec::new();
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(out);
        };
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let keys = &*self;
        self.range(
            prefix,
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
    /// fields' `fieldRef`s, and those it discloses lazily.
    pub(crate) fn membership_fields(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<Disclosing>, StorageError> {
        let mut out = Vec::new();
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(out);
        };
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let keys = &*self;
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let mut values = Values::new(value);
                let refs = Self::membership_refs(&mut values)?;
                let lazy = Self::membership_refs(&mut values)?;
                values.end()?;
                if refs.is_empty() && lazy.is_empty() {
                    return Ok(true);
                }
                let member = RemoteMember {
                    table: keys.table_of(&mut fields)?,
                    server_document_id: fields.packed()?,
                };
                out.push((member, refs, lazy));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn membership_superseded(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(());
        };
        for (_, refs, lazy) in self.membership_fields(identity, subscription)? {
            self.field_disclosers_moved(identity, page, &refs, &[])?;
            self.field_lazy_moved(identity, page, &lazy, &[])?;
        }
        Ok(())
    }

    /// Every subscription holding a row, in order.
    pub(crate) fn membership_subscriptions(
        &mut self,
        identity: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.scoped(Table::Subscriptions, identity)?.tag(NAMES);
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(fields.packed()?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Whether any subscription holds `table`'s row `server_document_id`.
    pub(crate) fn membership_row_held(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<bool, StorageError> {
        let prefix = self
            .tabled(Table::MembershipsByRow, identity, table)?
            .packed(server_document_id);
        self.held(&prefix)
    }
}
