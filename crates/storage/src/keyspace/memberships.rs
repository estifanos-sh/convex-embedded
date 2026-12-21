//! docs/spec/sync/pages.yaml, Unreturned
//! docs/spec/storage/layout.md, Memberships

use super::Keys;
use super::key::{Fields, Key};
use super::table::Table;
use crate::error::StorageError;
use crate::types::RemoteMember;

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unnumbered() -> StorageError {
    StorageError::corrupt("a subscription's ordinal", "a negative ordinal".to_owned())
}

const NAME: u8 = 0;

fn named(subscription: &str) -> Vec<u8> {
    Key::new(NAME).packed(subscription).into_bytes()
}

fn name(bytes: &[u8]) -> Result<String, StorageError> {
    Fields::new(bytes, 1).packed()
}

impl Keys<'_> {
    fn subscription_ordinal_key(&self, identity: &str, page: u64) -> Result<Key, StorageError> {
        Ok(self.scoped(Table::Subscriptions, identity)?.ordinal(page))
    }

    pub(crate) fn membership_page(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<u64>, StorageError> {
        Ok(self.page_lead(identity, subscription)?.ordinal)
    }

    pub(crate) fn subscription_carried(
        generation: i64,
        rest: &[u8],
        value: &[u8],
    ) -> Result<(Vec<u8>, Vec<u8>), StorageError> {
        let mut fields = Fields::new(rest, 0);
        let identity = fields.ordinal()?;
        let page = fields.ordinal()?;
        let key = Self::table_at(Table::RemoteHeldPages, generation)
            .ordinal(identity)
            .packed(&name(value)?)
            .into_bytes();
        Ok((key, super::remote::Lead::ordinal_only(page)))
    }

    pub(crate) fn membership_enter(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<u64, StorageError> {
        let (page, fresh) = self.page_ordinal(identity, subscription, &mut |keys| {
            let ordinals = keys.scoped(Table::Subscriptions, identity)?;
            let mut page = 1;
            keys.range(ordinals, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
                page = fields.ordinal()? + 1;
                Ok(false)
            })?;
            Ok(page)
        })?;
        if fresh {
            let back = self.subscription_ordinal_key(identity, page)?.into_bytes();
            self.write(back, named(subscription));
        }
        Ok(page)
    }

    pub(crate) fn membership_leave(
        &mut self,
        identity: &str,
        subscription: &str,
        page: u64,
    ) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let withheld = self.scoped(Table::Withheld, identity)?.ordinal(page);
        if self.held(prefix)? {
            self.done(withheld.into());
            return Ok(());
        }
        if self.held(withheld)? {
            return Ok(());
        }
        self.page_lead_write(identity, subscription, &mut |lead| lead.ordinal = None)?;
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

    /// docs/spec/storage/layout.md, Parts
    pub(crate) fn memberships_hold(
        &self,
        identity: &str,
        page: u64,
        rows: &[crate::types::ResultRow],
    ) -> Result<Vec<bool>, StorageError> {
        let base = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let at = base.as_bytes().len();
        let mut key = base;
        rows.iter()
            .map(|row| {
                key.truncate(at);
                key = self
                    .table_named(std::mem::take(&mut key), &row.table)?
                    .packed(&row.row_id);
                self.read_with(&key, &mut |_| {})
            })
            .collect()
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(crate) fn members_left(
        &self,
        identity: &str,
        page: u64,
        table: Table,
        members: &[crate::types::RemotePrint],
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let mut bytes = Vec::new();
        let mut spans = Vec::with_capacity(members.len());
        let mut key = Key::default();
        for member in members {
            key.truncate(0);
            key = self
                .table_named(std::mem::take(&mut key), &member.table)?
                .packed(&member.id);
            let start = bytes.len();
            bytes.extend_from_slice(key.as_bytes());
            spans.push(start..bytes.len());
        }
        spans.sort_unstable_by(|span, other| bytes[span.clone()].cmp(&bytes[other.clone()]));
        let prefix = self.scoped(table, identity)?.ordinal(page);
        let keys = self;
        let mut left = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                let rest = fields.rest();
                if spans
                    .binary_search_by(|span| bytes[span.clone()].cmp(rest))
                    .is_err()
                {
                    left.push(RemoteMember {
                        table: keys.table_of(&mut fields)?,
                        server_document_id: fields.packed()?,
                    });
                }
                Ok(true)
            },
        )?;
        Ok(left)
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

    pub(crate) fn membership_subscriptions(
        &mut self,
        identity: &str,
    ) -> Result<Vec<String>, StorageError> {
        let prefix = self.scoped(Table::Subscriptions, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, value| {
                out.push(name(value)?);
                Ok(true)
            },
        )?;
        out.sort_unstable();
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
            return self.held(prefix);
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
