//! Which rows each subscription holds: `[Memberships][identity][page][table][server id]` → empty,
//! and `[MembershipsByRow][identity][table][server id][page]` → empty, so a row finds whether a
//! subscription holds it. A server id is a packed field ([`Key::packed`]); `page` is the
//! subscription's ordinal, which `[Subscriptions][identity][NAMES][subscription]` → the ordinal
//! assigns while the subscription holds a row, one past the highest held, and
//! `[Subscriptions][identity][ORDINALS][page]` → the subscription, packed, names back: a
//! subscription is a 32-byte digest, which every membership would otherwise repeat. A page's part
//! of its query's result holds no copy of these: its members are its page's membership. A row a
//! page read and does not return is held apart, by table and id alone
//! (docs/spec/sync/pages.yaml, Unreturned): `[Withheld][identity][page][table][server id]` → empty
//! and `[WithheldByRow][identity][table][server id][page]` → empty.

use super::Keys;
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::RemoteMember;

const NAMES: u8 = 0;
const ORDINALS: u8 = 2;

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnumbered() -> StorageError {
    StorageError::Decode {
        expected: "a subscription's ordinal",
        index: 0,
        got: "a negative ordinal".to_owned(),
    }
}

/// A subscription's name as `[Subscriptions][ORDINALS]` keeps it: packed as a key field is
/// ([`Key::packed`]), so a page's is its digest's bytes.
fn named(subscription: &str) -> Vec<u8> {
    Key::new(ORDINALS).packed(subscription).into_bytes()
}

fn name(bytes: &[u8]) -> Result<String, StorageError> {
    Fields::new(bytes, 1).packed()
}

impl Keys<'_> {
    fn subscription_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::Subscriptions, identity)?
            .tag(NAMES)
            .packed(subscription))
    }

    fn subscription_ordinal_key(&self, identity: &str, page: u64) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::Subscriptions, identity)?
            .tag(ORDINALS)
            .ordinal(page))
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

    /// The ordinal `subscription` holds its rows under, assigning it one past the highest held
    /// when it holds none. An ordinal is freed only once nothing is held under it
    /// (`membership_leave`), so one handed out again names no stale membership.
    pub(crate) fn membership_enter(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<u64, StorageError> {
        if let Some(page) = self.membership_page(identity, subscription)? {
            return Ok(page);
        }
        let ordinals = self.scoped(Table::Subscriptions, identity)?.tag(ORDINALS);
        let mut page = 1;
        self.range(ordinals, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            page = fields.ordinal()? + 1;
            Ok(false)
        })?;
        let key = self.subscription_key(identity, subscription)?.into_bytes();
        self.write(
            key,
            Record::default()
                .int(i64::try_from(page).map_err(|_| unnumbered())?)
                .into_bytes(),
        );
        let back = self.subscription_ordinal_key(identity, page)?.into_bytes();
        self.write(back, named(subscription));
        Ok(page)
    }

    /// Frees the ordinal of `subscription`, whose rows are under `page`, once it holds none.
    pub(crate) fn membership_leave(
        &mut self,
        identity: &str,
        subscription: &str,
        page: u64,
    ) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let withheld = self.scoped(Table::Withheld, identity)?.ordinal(page);
        if self.held(&prefix)? || self.held(&withheld)? {
            return Ok(());
        }
        let key = self.subscription_key(identity, subscription)?.into_bytes();
        self.delete(key);
        let back = self.subscription_ordinal_key(identity, page)?.into_bytes();
        self.delete(back);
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
    ) -> Result<(), StorageError> {
        let key = self
            .membership_row(identity, page, &member.table, &member.server_document_id)?
            .into_bytes();
        self.write(key, Vec::new());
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
        self.delete(key);
        let row = self
            .membership_row_key(identity, page, member)?
            .into_bytes();
        self.delete(row);
        Ok(())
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

    fn withheld_keys(
        &self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        let key = self.scoped(Table::Withheld, identity)?.ordinal(page);
        let key = self.table_named(key, &member.table)?;
        let row = self
            .tabled(Table::WithheldByRow, identity, &member.table)?
            .packed(&member.server_document_id)
            .ordinal(page);
        Ok((
            key.packed(&member.server_document_id).into_bytes(),
            row.into_bytes(),
        ))
    }

    pub(crate) fn withheld_write(
        &mut self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<(), StorageError> {
        let (key, row) = self.withheld_keys(identity, page, member)?;
        self.write(key, Vec::new());
        self.write(row, Vec::new());
        Ok(())
    }

    pub(crate) fn withheld_delete(
        &mut self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<(), StorageError> {
        let (key, row) = self.withheld_keys(identity, page, member)?;
        self.delete(key);
        self.delete(row);
        Ok(())
    }

    pub(crate) fn withheld_holds(
        &self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<bool, StorageError> {
        let (key, _) = self.withheld_keys(identity, page, member)?;
        self.read_with(&key, &mut |_| {})
    }

    pub(crate) fn withheld(
        &mut self,
        identity: &str,
        page: u64,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let mut out = Vec::new();
        let prefix = self.scoped(Table::Withheld, identity)?.ordinal(page);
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

    pub(crate) fn withheld_pages(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Vec<u64>, StorageError> {
        let prefix = self
            .tabled(Table::WithheldByRow, identity, table)?
            .packed(server_document_id);
        let mut pages = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                pages.push(fields.ordinal()?);
                Ok(true)
            },
        )?;
        Ok(pages)
    }

    pub(crate) fn withheld_row_held(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<bool, StorageError> {
        let prefix = self
            .tabled(Table::WithheldByRow, identity, table)?
            .packed(server_document_id);
        self.held(&prefix)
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

    pub(crate) fn membership_row_subscriptions(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self
            .tabled(Table::MembershipsByRow, identity, table)?
            .packed(server_document_id);
        let mut pages = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                pages.push(fields.ordinal()?);
                Ok(true)
            },
        )?;
        let mut out = Vec::with_capacity(pages.len());
        for page in pages {
            let key = self.subscription_ordinal_key(identity, page)?;
            if let Some(bytes) = self.read(key)? {
                out.push(name(&bytes)?);
            }
        }
        Ok(out)
    }

    /// Whether any subscription holds `table`'s row `server_document_id`, of those `live` names.
    pub(crate) fn membership_row_held(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
        live: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<bool, StorageError> {
        let prefix = self
            .tabled(Table::MembershipsByRow, identity, table)?
            .packed(server_document_id);
        let Some(live) = live else {
            return self.held(&prefix);
        };
        let mut pages = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                pages.push(fields.ordinal()?);
                Ok(true)
            },
        )?;
        for page in pages {
            let key = self.subscription_ordinal_key(identity, page)?;
            if let Some(bytes) = self.read(key)?
                && live(&name(&bytes)?)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
