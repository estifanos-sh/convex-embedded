//! A text's paged projection and a row's device fields, each under `[identity][table][row]
//! [field]…`:
//!
//! - roots: `[ProjectionRoots]…[container]` → the epoch, version and layout it was derived for,
//!   and the root;
//! - pages: `[ProjectionPages]…[digest]` → the page's bytes;
//! - insertion index: `[ProjectionIndex]…[insert][start]` → the leaf's label and position, with
//!   `[ProjectionIndexByLabel]…[label][insert][start]` finding a label's rows;
//! - device fields: `[LocalFields]…` → the value's JSON and its clock.

use super::key::Key;
use super::merge::Place;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;

/// How a test rewrites each value of a table.
#[cfg(feature = "testkit")]
type Rewrite<'r> = dyn FnMut(&[u8]) -> Result<Vec<u8>, StorageError> + 'r;

/// A projection root as stored: epoch, version, layout and root.
pub(crate) type Root = (i64, i64, String, String);

/// One device field of a row, as a migration pages them across identities.
pub(crate) struct LocalField {
    pub(crate) identity: String,
    pub(crate) table: String,
    pub(crate) id: String,
    pub(crate) field: String,
    pub(crate) value: String,
}

impl Keys<'_> {
    fn place_key(&self, table: Table, place: Place<'_>) -> Key {
        self.table(table)
            .text(place.identity)
            .text(place.table)
            .text(place.row)
            .text(place.field)
    }

    pub(crate) fn projection_root_read(
        &mut self,
        place: Place<'_>,
        container: &str,
    ) -> Result<Option<Root>, StorageError> {
        let key = self
            .place_key(Table::ProjectionRoots, place)
            .text(container);
        let Some(bytes) = self.read(key.as_bytes())? else {
            return Ok(None);
        };
        let mut values = Values::new(&bytes);
        let root = (values.int()?, values.int()?, values.text()?, values.text()?);
        Ok(Some(root))
    }

    pub(crate) fn projection_root_write(
        &mut self,
        place: Place<'_>,
        container: &str,
        root: (i64, i64, &str, &str),
    ) {
        let key = self
            .place_key(Table::ProjectionRoots, place)
            .text(container)
            .into_bytes();
        let record = Record::default()
            .int(root.0)
            .int(root.1)
            .text(root.2)
            .text(root.3);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn projection_page_read(
        &mut self,
        place: Place<'_>,
        digest: &[u8],
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let key = self.place_key(Table::ProjectionPages, place).fixed(digest);
        self.read(key.as_bytes())
    }

    pub(crate) fn projection_page_write(
        &mut self,
        place: Place<'_>,
        digest: &[u8],
        bytes: Vec<u8>,
    ) {
        let key = self
            .place_key(Table::ProjectionPages, place)
            .fixed(digest)
            .into_bytes();
        self.write(key, bytes);
    }

    pub(crate) fn projection_page_delete(&mut self, place: Place<'_>, digest: &[u8]) {
        let key = self
            .place_key(Table::ProjectionPages, place)
            .fixed(digest)
            .into_bytes();
        self.delete(key);
    }

    /// The label and leaf of the last indexed start of `insert` at or before `offset`.
    pub(crate) fn projection_index_locate(
        &mut self,
        place: Place<'_>,
        insert: &str,
        offset: i64,
    ) -> Result<Option<(String, i64)>, StorageError> {
        let prefix = self.place_key(Table::ProjectionIndex, place).text(insert);
        let after = offset
            .checked_add(1)
            .map(|past| prefix.clone().int(past).into_bytes());
        let mut found = None;
        self.range(
            &prefix,
            after.as_deref(),
            lsm::Order::Desc,
            1,
            &mut |_, value| {
                let mut values = Values::new(value);
                found = Some((values.text()?, values.int()?));
                Ok(false)
            },
        )?;
        Ok(found)
    }

    pub(crate) fn projection_index_write(
        &mut self,
        place: Place<'_>,
        insert: &str,
        start: i64,
        label: &str,
        leaf: i64,
    ) {
        let key = self
            .place_key(Table::ProjectionIndex, place)
            .text(insert)
            .int(start)
            .into_bytes();
        self.write(key, Record::default().text(label).int(leaf).into_bytes());
        let by_label = self
            .place_key(Table::ProjectionIndexByLabel, place)
            .text(label)
            .text(insert)
            .int(start)
            .into_bytes();
        self.write(by_label, Vec::new());
    }

    /// Deletes every index row whose leaf is `label`.
    pub(crate) fn projection_index_label_delete(
        &mut self,
        place: Place<'_>,
        label: &str,
    ) -> Result<(), StorageError> {
        let prefix = self
            .place_key(Table::ProjectionIndexByLabel, place)
            .text(label);
        let mut rows = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                rows.push((fields.text()?, fields.int()?));
                Ok(true)
            },
        )?;
        for (insert, start) in rows {
            let key = self
                .place_key(Table::ProjectionIndex, place)
                .text(&insert)
                .int(start)
                .into_bytes();
            self.delete(key);
        }
        self.clear(&prefix);
        Ok(())
    }

    pub(crate) fn projection_index_clear(&mut self, place: Place<'_>) {
        let index = self.place_key(Table::ProjectionIndex, place);
        self.clear(&index);
        let by_label = self.place_key(Table::ProjectionIndexByLabel, place);
        self.clear(&by_label);
    }

    pub(crate) fn local_field_write(&mut self, place: Place<'_>, value_json: &str, clock: f64) {
        let key = self.place_key(Table::LocalFields, place).into_bytes();
        let record = Record::default().text(value_json).real(clock);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn local_field_delete(&mut self, place: Place<'_>) {
        let key = self.place_key(Table::LocalFields, place).into_bytes();
        self.delete(key);
    }

    fn local_row(&self, identity: &str, table: &str, id: &str) -> Key {
        self.table(Table::LocalFields)
            .text(identity)
            .text(table)
            .text(id)
    }

    /// Each device field of a row with its value's JSON, by field.
    pub(crate) fn local_fields(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
        visit: &mut dyn FnMut(&str, &str) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let prefix = self.local_row(identity, table, id);
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let field = fields.text()?;
                visit(&field, Values::new(value).text_ref()?)?;
                Ok(true)
            },
        )
    }

    pub(crate) fn local_fields_delete(&mut self, identity: &str, table: &str, id: &str) {
        let prefix = self.local_row(identity, table, id);
        self.clear(&prefix);
    }

    /// Copies a row's device fields to `to_id`, keeping any `to_id` already holds.
    pub(crate) fn local_fields_rekey(
        &mut self,
        identity: &str,
        table: &str,
        from_id: &str,
        to_id: &str,
    ) -> Result<(), StorageError> {
        let prefix = self.local_row(identity, table, from_id);
        let mut held = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                held.push((fields.text()?, value.to_vec()));
                Ok(true)
            },
        )?;
        for (field, value) in held {
            let key = self
                .local_row(identity, table, to_id)
                .text(&field)
                .into_bytes();
            if self.read(&key)?.is_none() {
                self.write(key, value);
            }
        }
        Ok(())
    }

    /// Up to `limit` device fields of every identity strictly after `after`, in key order.
    pub(crate) fn local_fields_after(
        &mut self,
        after: (&str, &str, &str, &str),
        limit: usize,
    ) -> Result<Vec<LocalField>, StorageError> {
        let prefix = self.table(Table::LocalFields);
        let after = prefix
            .clone()
            .text(after.0)
            .text(after.1)
            .text(after.2)
            .text(after.3)
            .into_bytes();
        let mut out = Vec::new();
        self.range(
            &prefix,
            Some(&after),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                out.push(LocalField {
                    identity: fields.text()?,
                    table: fields.text()?,
                    id: fields.text()?,
                    field: fields.text()?,
                    value: Values::new(value).text()?,
                });
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Rewrites every projection root's version and layout, so a test can stale them.
    #[cfg(feature = "testkit")]
    pub(crate) fn projection_roots_rewrite(
        &mut self,
        rewrite: &dyn Fn(i64, &str) -> (i64, String),
    ) -> Result<(), StorageError> {
        self.table_rewrite(Table::ProjectionRoots, &mut |bytes| {
            let mut values = Values::new(bytes);
            let epoch = values.int()?;
            let (version, layout) = rewrite(values.int()?, values.text_ref()?);
            let root = values.text_ref()?;
            Ok(Record::default()
                .int(epoch)
                .int(version)
                .text(&layout)
                .text(root)
                .into_bytes())
        })
    }

    /// Rewrites every projection page's bytes, so a test can corrupt them.
    #[cfg(feature = "testkit")]
    pub(crate) fn projection_pages_rewrite(
        &mut self,
        rewrite: &dyn Fn(&[u8]) -> Vec<u8>,
    ) -> Result<(), StorageError> {
        self.table_rewrite(Table::ProjectionPages, &mut |bytes| Ok(rewrite(bytes)))
    }

    #[cfg(feature = "testkit")]
    fn table_rewrite(
        &mut self,
        table: Table,
        rewrite: &mut Rewrite<'_>,
    ) -> Result<(), StorageError> {
        let prefix = self.table(table);
        let mut rewritten = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |fields, value| {
                let mut key = prefix.as_bytes().to_vec();
                key.extend_from_slice(fields.rest());
                rewritten.push((key, rewrite(value)?));
                Ok(true)
            },
        )?;
        for (key, value) in rewritten {
            self.write(key, value);
        }
        Ok(())
    }

    /// How many projection pages the active generation holds.
    #[cfg(feature = "testkit")]
    pub(crate) fn projection_pages_count(&mut self) -> Result<usize, StorageError> {
        let prefix = self.table(Table::ProjectionPages);
        let mut count = 0;
        self.range(&prefix, None, lsm::Order::Asc, usize::MAX, &mut |_, _| {
            count += 1;
            Ok(true)
        })?;
        Ok(count)
    }
}
