//! Each held field's place, the pages that disclose it, and the marks a reopen reads
//! (docs/spec/fields/feeds.yaml, Durable).

use super::memberships::NAMES;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::fields::Shown;
use crate::keyspace::fields::FieldPlace;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Dropped = 0,
    Draining = 1,
    Followed = 2,
    Unpinned = 3,
    Pinning = 4,
    Parked = 5,
    /// docs/spec/fields/disclosure.yaml, Receipt
    Placing = 6,
    /// docs/spec/fields/sequencer.yaml, Lag
    Heading = 7,
}

impl Keys<'_> {
    fn field_name_key(&self, identity: &str, name: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::FieldNames, identity, &[name])?
            .into_bytes())
    }

    pub(crate) fn field_name_write(
        &mut self,
        identity: &str,
        name: &str,
        (table, row, field): (&str, &str, &str),
    ) -> Result<(), StorageError> {
        let key = self.field_name_key(identity, name)?;
        let record = Record::default().text(table).text(row).text(field);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn field_name_read(
        &self,
        identity: &str,
        name: &str,
    ) -> Result<Option<FieldPlace>, StorageError> {
        let key = self.field_name_key(identity, name)?;
        let Some(bytes) = self.read(&key)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let place = (values.text()?, values.text()?, values.text()?);
        values.end()?;
        Ok(Some(place))
    }

    pub(crate) fn field_name_delete(
        &mut self,
        identity: &str,
        name: &str,
    ) -> Result<(), StorageError> {
        let key = self.field_name_key(identity, name)?;
        self.delete_held(key)
    }

    pub(crate) fn field_names(&self, identity: &str) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.range(
            self.scoped(Table::FieldNames, identity)?,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                names.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(names)
    }

    fn field_mark_key(
        &self,
        identity: &str,
        mark: Mark,
        name: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::FieldMarks, identity)?
            .tag(mark as u8)
            .text(name)
            .into_bytes())
    }

    pub(crate) fn field_mark(
        &mut self,
        identity: &str,
        mark: Mark,
        name: &str,
    ) -> Result<(), StorageError> {
        let key = self.field_mark_key(identity, mark, name)?;
        self.write(key, Vec::new());
        Ok(())
    }

    pub(crate) fn field_unmark(
        &mut self,
        identity: &str,
        mark: Mark,
        name: &str,
    ) -> Result<(), StorageError> {
        let key = self.field_mark_key(identity, mark, name)?;
        self.delete_held(key)
    }

    pub(crate) fn field_marked(
        &self,
        identity: &str,
        mark: Mark,
        name: &str,
    ) -> Result<bool, StorageError> {
        let key = self.field_mark_key(identity, mark, name)?;
        self.read_with(&key, &mut |_| {})
    }

    pub(crate) fn field_marks(
        &self,
        identity: &str,
        mark: Mark,
    ) -> Result<Vec<String>, StorageError> {
        let mut names = Vec::new();
        self.range(
            self.scoped(Table::FieldMarks, identity)?.tag(mark as u8),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                names.push(fields.text()?);
                Ok(true)
            },
        )?;
        Ok(names)
    }

    pub(crate) fn field_marks_clear(
        &mut self,
        identity: &str,
        mark: Mark,
    ) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::FieldMarks, identity)?.tag(mark as u8);
        let end = prefix.end();
        self.delete_range(prefix.into_bytes(), end);
        Ok(())
    }

    pub(crate) fn field_heading_read(
        &self,
        identity: &str,
        name: &str,
    ) -> Result<Option<u64>, StorageError> {
        let key = self.field_mark_key(identity, Mark::Heading, name)?;
        self.read(&key)?
            .map(|bytes| super::fields::be(&bytes))
            .transpose()
    }

    pub(crate) fn field_heading_write(
        &mut self,
        identity: &str,
        name: &str,
        counter: u64,
    ) -> Result<(), StorageError> {
        let key = self.field_mark_key(identity, Mark::Heading, name)?;
        self.write(key, counter.to_be_bytes().to_vec());
        Ok(())
    }

    pub(crate) fn field_headings(
        &self,
        identity: &str,
        limit: usize,
    ) -> Result<Vec<(String, u64)>, StorageError> {
        let mut headings = Vec::new();
        self.range(
            self.scoped(Table::FieldMarks, identity)?
                .tag(Mark::Heading as u8),
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                headings.push((fields.text()?, super::fields::be(value)?));
                Ok(true)
            },
        )?;
        Ok(headings)
    }

    fn field_discloser_key(
        &self,
        identity: &str,
        name: &str,
        page: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::FieldDisclosers, identity, &[name])?
            .ordinal(page)
            .into_bytes())
    }

    pub(crate) fn field_disclosed(&self, identity: &str, name: &str) -> Result<bool, StorageError> {
        self.held(&self.keyed(Table::FieldDisclosers, identity, &[name])?)
    }

    pub(crate) fn field_discloser(
        &self,
        identity: &str,
        name: &str,
    ) -> Result<Option<u64>, StorageError> {
        let mut page = None;
        self.range(
            self.keyed(Table::FieldDisclosers, identity, &[name])?,
            None,
            lsm::Order::Asc,
            1,
            &mut |mut fields, _| {
                page = Some(fields.ordinal()?);
                Ok(false)
            },
        )?;
        Ok(page)
    }

    /// Scans every held page's subscription: a refusal's path, never a page write's.
    pub(crate) fn field_disclosers(
        &self,
        identity: &str,
        name: &str,
    ) -> Result<Vec<String>, StorageError> {
        let mut pages = Vec::new();
        self.range(
            self.keyed(Table::FieldDisclosers, identity, &[name])?,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                pages.push(fields.ordinal()?);
                Ok(true)
            },
        )?;
        if pages.is_empty() {
            return Ok(Vec::new());
        }
        let mut subscriptions = Vec::with_capacity(pages.len());
        self.range(
            self.scoped(Table::Subscriptions, identity)?.tag(NAMES),
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let page = u64::try_from(Values::new(value).int()?).unwrap_or(u64::MAX);
                if pages.contains(&page) {
                    subscriptions.push(fields.packed()?);
                }
                Ok(subscriptions.len() < pages.len())
            },
        )?;
        Ok(subscriptions)
    }

    pub(crate) fn field_disclosers_moved(
        &mut self,
        identity: &str,
        page: u64,
        old: &[String],
        new: &[String],
    ) -> Result<(), StorageError> {
        for name in old.iter().filter(|name| !new.contains(name)) {
            let key = self.field_discloser_key(identity, name, page)?;
            self.delete(key);
            if !self.field_disclosed(identity, name)?
                && self.field_name_read(identity, name)?.is_some()
            {
                self.field_mark(identity, Mark::Dropped, name)?;
            }
        }
        for name in new.iter().filter(|name| !old.contains(name)) {
            let key = self.field_discloser_key(identity, name, page)?;
            self.write(key, Vec::new());
            self.field_unmark(identity, Mark::Dropped, name)?;
            self.field_unmark(identity, Mark::Draining, name)?;
        }
        Ok(())
    }

    fn field_lazy_key(
        &self,
        identity: &str,
        name: &str,
        page: u64,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::FieldLazy, identity, &[name])?
            .ordinal(page)
            .into_bytes())
    }

    /// docs/spec/fields/disclosure.yaml, Absent
    pub(crate) fn field_started(&self, identity: &str, name: &str) -> Result<bool, StorageError> {
        self.held(&self.keyed(Table::FieldLazy, identity, &[name])?)
    }

    /// docs/spec/fields/disclosure.yaml, Follow
    pub(crate) fn field_let_go(&mut self, identity: &str, name: &str) -> Result<(), StorageError> {
        let key = self.field_lazy_key(identity, name, 0)?;
        self.write(key, Vec::new());
        Ok(())
    }

    fn field_shown_key(&self, identity: &str, name: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::FieldShown, identity, &[name])?
            .into_bytes())
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    pub(crate) fn field_shown_write(
        &mut self,
        identity: &str,
        name: &str,
        (table, row, field): (&str, &str, &str),
        value: &value::Value,
    ) -> Result<(), StorageError> {
        let key = self.field_shown_key(identity, name)?;
        let record = Record::default()
            .text(table)
            .text(row)
            .text(field)
            .value(value);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn field_shown_take(
        &mut self,
        identity: &str,
        name: &str,
    ) -> Result<Option<Shown>, StorageError> {
        let key = self.field_shown_key(identity, name)?;
        let Some(bytes) = self.read(&key)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let shown = Shown {
            name: name.to_owned(),
            table: values.text()?,
            row: values.text()?,
            field: values.text()?,
        };
        self.delete(key);
        Ok(Some(shown))
    }

    pub(crate) fn field_shown_read(
        &self,
        identity: &str,
        name: &str,
    ) -> Result<Option<value::Value>, StorageError> {
        let key = self.field_shown_key(identity, name)?;
        let Some(bytes) = self.read(&key)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        values.text_ref()?;
        values.text_ref()?;
        values.text_ref()?;
        let value = values.value()?;
        values.end()?;
        Ok(Some(value))
    }

    /// docs/spec/sync/push.yaml, Forward
    pub(crate) fn field_shown_replace(
        &mut self,
        identity: &str,
        name: &str,
        value: &value::Value,
    ) -> Result<Option<Shown>, StorageError> {
        let key = self.field_shown_key(identity, name)?;
        let Some(bytes) = self.read(&key)? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let shown = Shown {
            name: name.to_owned(),
            table: values.text()?,
            row: values.text()?,
            field: values.text()?,
        };
        self.field_shown_write(
            identity,
            name,
            (&shown.table, &shown.row, &shown.field),
            value,
        )?;
        Ok(Some(shown))
    }

    pub(crate) fn field_shown_delete(
        &mut self,
        identity: &str,
        name: &str,
    ) -> Result<bool, StorageError> {
        let key = self.field_shown_key(identity, name)?;
        if !self.read_with(&key, &mut |_| {})? {
            return Ok(false);
        }
        self.delete(key);
        Ok(true)
    }

    pub(crate) fn field_shown_list(&self, identity: &str) -> Result<Vec<Shown>, StorageError> {
        let mut shown = Vec::new();
        self.range(
            self.scoped(Table::FieldShown, identity)?,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let mut values = Values::new(value);
                shown.push(Shown {
                    name: fields.text()?,
                    table: values.text()?,
                    row: values.text()?,
                    field: values.text()?,
                });
                Ok(true)
            },
        )?;
        Ok(shown)
    }

    pub(crate) fn field_shown_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        let prefix = self.scoped(Table::FieldShown, identity)?;
        let end = prefix.end();
        self.delete_range(prefix.into_bytes(), end);
        Ok(())
    }

    pub(crate) fn field_lazy_moved(
        &mut self,
        identity: &str,
        page: u64,
        old: &[String],
        new: &[String],
    ) -> Result<(), StorageError> {
        for name in old.iter().filter(|name| !new.contains(name)) {
            let key = self.field_lazy_key(identity, name, page)?;
            self.delete(key);
        }
        for name in new.iter().filter(|name| !old.contains(name)) {
            let key = self.field_lazy_key(identity, name, page)?;
            self.write(key, Vec::new());
        }
        Ok(())
    }
}
