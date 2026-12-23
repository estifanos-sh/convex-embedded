//! docs/spec/sync/pages.yaml, Unreturned
//! docs/spec/storage/layout.md, Memberships

use std::collections::hash_map::Entry;

use rustc_hash::FxHashMap;

use super::Keys;
use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{RemoteMember, RemotePrint};

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unnumbered() -> StorageError {
    StorageError::corrupt("a subscription's ordinal", "a negative ordinal".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn print_corrupt() -> StorageError {
    StorageError::corrupt("a page's membership", "a fingerprint".to_owned())
}

/// docs/spec/storage/layout.md, Memberships
struct Printed {
    print: [u8; 8],
    rewritten: bool,
}

impl Printed {
    fn encode(&self) -> Vec<u8> {
        Record::with_capacity(1 + self.print.len())
            .flag(self.rewritten)
            .raw(&self.print)
            .into_bytes()
    }

    fn decode(value: &[u8]) -> Result<Self, StorageError> {
        let rewritten = Values::new(value).flag()?;
        let print = value
            .get(1..)
            .and_then(|print| print.try_into().ok())
            .ok_or_else(print_corrupt)?;
        Ok(Self { print, rewritten })
    }
}

/// docs/spec/storage/layout.md, Memberships; docs/spec/principles.yaml, Cost
pub(crate) type PageNames = FxHashMap<u64, String>;

/// docs/spec/sync/pages.yaml, Rewritten
type Pages<'a> = (Option<u64>, &'a dyn Fn(&str) -> bool);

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
        if self.held(prefix)? {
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
        (table, server_document_id): (&str, &str),
    ) -> Result<Key, StorageError> {
        Ok(self
            .membership_row_prefix(identity, table, server_document_id)?
            .ordinal(page))
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(crate) fn membership_write(
        &mut self,
        identity: &str,
        page: u64,
        print: &RemotePrint,
        entered: bool,
    ) -> Result<(), StorageError> {
        let row = (&*print.table, &*print.id);
        let key = self.membership_row(identity, page, row.0, row.1)?;
        let printed = Printed {
            print: print.print,
            rewritten: print.rewritten,
        };
        self.write(key.into_bytes(), printed.encode());
        if entered {
            let key = self.membership_row_key(identity, page, row)?;
            self.write(key.into_bytes(), Vec::new());
        }
        Ok(())
    }

    pub(crate) fn membership_delete(
        &mut self,
        identity: &str,
        page: u64,
        member: &RemoteMember,
    ) -> Result<(), StorageError> {
        let row = (&*member.table, &*member.server_document_id);
        let key = self.membership_row(identity, page, row.0, row.1)?;
        self.delete(key.into_bytes());
        let key = self.membership_row_key(identity, page, row)?;
        self.delete(key.into_bytes());
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn held_prints(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<std::sync::Arc<[RemotePrint]>, StorageError> {
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(std::sync::Arc::from([]));
        };
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        let mut prints = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let Printed { print, rewritten } = Printed::decode(value)?;
                prints.push(RemotePrint {
                    print,
                    table: self.table_of(&mut fields)?.into(),
                    id: fields.packed()?.into(),
                    rewritten,
                });
                Ok(true)
            },
        )?;
        Ok(prints.into())
    }

    /// docs/spec/queries/watches.yaml, `StoreRefused`
    pub(crate) fn memberships_unprint(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(());
        };
        for print in &*self.held_prints(identity, subscription)? {
            if !print.rewritten {
                let print = RemotePrint {
                    rewritten: true,
                    ..print.clone()
                };
                self.membership_write(identity, page, &print, false)?;
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn membership_row_unprint(
        &mut self,
        identity: &str,
        (table, id): (&str, &str),
        (own, drops): Pages<'_>,
        (names, unprinted): (&mut PageNames, &mut Vec<(String, [u8; 8])>),
    ) -> Result<(), StorageError> {
        let mut pages = Vec::new();
        self.membership_row_pages(identity, table, id, &mut pages)?;
        for page in pages {
            if own == Some(page) {
                continue;
            }
            let key = self.membership_row(identity, page, table, id)?.into_bytes();
            let Some(held) = self.read(&key)? else {
                return Err(print_corrupt());
            };
            let held = Printed::decode(&held)?;
            if held.rewritten {
                continue;
            }
            let Some(subscription) = self.membership_page_named(identity, page, names)? else {
                return Err(print_corrupt());
            };
            if !drops(subscription) {
                continue;
            }
            let printed = Printed {
                rewritten: true,
                ..held
            };
            unprinted.push((subscription.to_owned(), held.print));
            self.write(key, printed.encode());
        }
        Ok(())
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

    pub(crate) fn memberships(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let Some(page) = self.membership_page(identity, subscription)? else {
            return Ok(Vec::new());
        };
        let prefix = self.scoped(Table::Memberships, identity)?.ordinal(page);
        self.members(prefix)
    }

    pub(super) fn members(&mut self, prefix: Key) -> Result<Vec<RemoteMember>, StorageError> {
        let keys = &*self;
        let mut out = Vec::new();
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
        let mut pages = Vec::new();
        self.membership_row_pages(identity, table, server_document_id, &mut pages)?;
        let mut out = Vec::with_capacity(pages.len());
        for page in pages {
            out.extend(self.membership_page_name(identity, page)?);
        }
        Ok(out)
    }

    pub(crate) fn membership_row_held(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<bool, StorageError> {
        let prefix = self.membership_row_prefix(identity, table, server_document_id)?;
        self.held(prefix)
    }

    fn membership_row_prefix(
        &self,
        identity: &str,
        table: &str,
        server_document_id: &str,
    ) -> Result<Key, StorageError> {
        Ok(self
            .tabled(Table::MembershipsByRow, identity, table)?
            .packed(server_document_id))
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn membership_row_pages(
        &mut self,
        identity: &str,
        table: &str,
        server_document_id: &str,
        pages: &mut Vec<u64>,
    ) -> Result<(), StorageError> {
        let prefix = self.membership_row_prefix(identity, table, server_document_id)?;
        pages.clear();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                pages.push(fields.ordinal()?);
                Ok(true)
            },
        )
    }

    fn membership_page_named<'n>(
        &mut self,
        identity: &str,
        page: u64,
        names: &'n mut PageNames,
    ) -> Result<Option<&'n str>, StorageError> {
        Ok(match names.entry(page) {
            Entry::Occupied(held) => Some(held.into_mut()),
            Entry::Vacant(slot) => self
                .membership_page_name(identity, page)?
                .map(|name| &**slot.insert(name)),
        })
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn membership_page_name(
        &mut self,
        identity: &str,
        page: u64,
    ) -> Result<Option<String>, StorageError> {
        let key = self.subscription_ordinal_key(identity, page)?;
        self.read(key)?.map(|bytes| name(&bytes)).transpose()
    }
}
