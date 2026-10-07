//! A text's paged projection, under `[identity][table][row][field]…`:
//!
//! - roots: `[ProjectionRoots]…[container]` → the manifest version and layout it was derived for,
//!   and the root;
//! - pages: `[ProjectionPages]…[digest]` → the page's bytes.

use super::key::Key;
use super::merge::Place;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;

/// How a test rewrites each value of a table.
#[cfg(feature = "testkit")]
type Rewrite<'r> = dyn FnMut(&[u8]) -> Result<Vec<u8>, StorageError> + 'r;

/// A projection root as stored: version, layout and root.
pub(crate) type Root = (i64, String, String);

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
        let root = (values.int()?, values.text()?, values.text()?);
        Ok(Some(root))
    }

    pub(crate) fn projection_root_write(
        &mut self,
        place: Place<'_>,
        container: &str,
        root: (i64, &str, &str),
    ) {
        let key = self
            .place_key(Table::ProjectionRoots, place)
            .text(container)
            .into_bytes();
        let record = Record::default().int(root.0).text(root.1).text(root.2);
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

    pub(crate) fn projection_pages_clear(&mut self, place: Place<'_>) {
        let pages = self.place_key(Table::ProjectionPages, place);
        self.clear(&pages);
    }

    /// Rewrites every projection root's version and layout, so a test can stale them.
    #[cfg(feature = "testkit")]
    pub(crate) fn projection_roots_rewrite(
        &mut self,
        rewrite: &dyn Fn(i64, &str) -> (i64, String),
    ) -> Result<(), StorageError> {
        self.table_rewrite(Table::ProjectionRoots, &mut |bytes| {
            let mut values = Values::new(bytes);
            let (version, layout) = rewrite(values.int()?, values.text_ref()?);
            let root = values.text_ref()?;
            Ok(Record::default()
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
        self.count(&prefix)
    }
}
