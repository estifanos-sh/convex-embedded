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

    /// The key `place`'s pages are filed under, which each page's digest extends.
    pub(crate) fn projection_pages_key(&self, place: Place<'_>) -> Key {
        self.place_key(Table::ProjectionPages, place)
    }

    /// Copies the page `digest` names under `pages` into `out`; answers whether it is held.
    /// `pages` comes back as it went in, so one key serves every page of a read.
    pub(crate) fn projection_page_copy(
        &mut self,
        pages: &mut Key,
        digest: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        let len = pages.as_bytes().len();
        pages.append(digest);
        let held = self.read_with(pages.as_bytes(), &mut |bytes| {
            out.clear();
            out.extend_from_slice(bytes);
        });
        pages.truncate(len);
        held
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
}
