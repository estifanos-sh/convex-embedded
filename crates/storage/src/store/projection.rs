//! A text field's paged projection, persisted beside its history.
//!
//! The projection is written through in the transaction that stages the field at a new manifest
//! version, so a rollback drops it together with the manifest. Its root names the scope it was
//! derived for — epoch, manifest version and layout — and a read uses it only while all three
//! still hold; anything else falls back to hydrating the history. Pages are content addressed
//! within their field: a version that changes one leaf writes that leaf, its interior page and a
//! root, and the pages the superseded root named and the new one does not are deleted with it.

use std::collections::{HashMap, HashSet};

use super::{text_value, StorageError, Txn, Value};
use crate::field::{Located, MergeField, PageStore, TextRoot};
use crate::sql;
use crate::types::{MergeFieldKind, MergeFieldManifest};

/// The container a text field's projection serves: its root.
const ROOT: &str = "";

/// The layout a root was written in: the storage binding contract, which moves with every change
/// to the code that renders the pages. A root in any other layout is stale.
fn layout() -> &'static str {
    crate::contract::CURRENT_STORAGE_BINDING_CONTRACT_ID
}

/// One field's projection pages, read by digest.
pub(crate) struct StoredPages<'a, 'txn> {
    txn: &'a Txn<'txn>,
    manifest: &'a MergeFieldManifest,
    /// Pages written in this transaction but not yet flushed, read before the table.
    fresh: Option<&'a HashMap<[u8; 32], Vec<u8>>>,
}

impl<'a, 'txn> StoredPages<'a, 'txn> {
    pub(crate) fn new(txn: &'a Txn<'txn>, manifest: &'a MergeFieldManifest) -> Self {
        Self {
            txn,
            manifest,
            fresh: None,
        }
    }

    fn key(&self) -> Vec<Value> {
        vec![
            text_value(self.txn.identity_key),
            text_value(&self.manifest.table),
            text_value(&self.manifest.row_id),
            text_value(&self.manifest.field),
        ]
    }
}

impl PageStore for StoredPages<'_, '_> {
    fn read(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        if let Some(page) = self.fresh.and_then(|fresh| fresh.get(digest)) {
            return Some(page.clone());
        }
        #[cfg(test)]
        PAGE_READS.with(|reads| reads.set(reads.get() + 1));
        let mut params = self.key();
        params.push(Value::Blob(digest.to_vec()));
        let page = self
            .txn
            .driver
            .run_row(sql::merge_state::READ_PROJECTION_PAGE, params, |row| {
                Ok(row.blob(0)?.to_vec())
            })
            .ok()
            .flatten();
        #[cfg(test)]
        PAGE_BYTES.with(|bytes| bytes.set(bytes.get() + page.as_ref().map_or(0, Vec::len)));
        page
    }

    fn locate(&self, insert: &str, offset: u16) -> Option<(String, usize)> {
        let mut params = self.key();
        params.push(text_value(insert));
        params.push(Value::from_i64(i64::from(offset)));
        self.txn
            .driver
            .run_row(sql::merge_state::READ_PROJECTION_INDEX, params, |row| {
                Ok((
                    row.text(0)?,
                    usize::try_from(row.int(1)?).unwrap_or(usize::MAX),
                ))
            })
            .ok()
            .flatten()
    }
}

#[cfg(test)]
thread_local! {
    /// Projection pages read from the table, so cost gates count pages rather than time.
    pub(crate) static PAGE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Bytes of projection pages read from the table.
    pub(crate) static PAGE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Projection pages built by writes.
    pub(crate) static PAGE_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Fields hydrated from their history.
    pub(crate) static HYDRATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Reads served only by hydration, so a test can compare both paths.
    pub(crate) static PAGED_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a read may be answered from a paged projection.
pub(super) fn paged_reads() -> bool {
    #[cfg(test)]
    if PAGED_OFF.with(std::cell::Cell::get) {
        return false;
    }
    true
}

#[cfg(test)]
#[path = "projection_tests.rs"]
mod tests;

type StoredRoot = (i64, i64, String, String);

impl Txn<'_> {
    fn merge_projection_stored(
        &self,
        manifest: &MergeFieldManifest,
    ) -> Result<Option<StoredRoot>, StorageError> {
        self.driver.run_row(
            sql::merge_state::READ_PROJECTION_ROOT,
            vec![
                text_value(self.identity_key),
                text_value(&manifest.table),
                text_value(&manifest.row_id),
                text_value(&manifest.field),
                text_value(ROOT),
            ],
            |row| Ok((row.int(0)?, row.int(1)?, row.text(2)?, row.text(3)?)),
        )
    }

    /// The projection root `manifest`'s field holds at exactly its epoch, version and the current
    /// layout, or `None` when there is none that still describes it.
    pub(super) fn merge_projection_root(
        &self,
        manifest: &MergeFieldManifest,
    ) -> Result<Option<TextRoot>, StorageError> {
        if manifest.kind != MergeFieldKind::Text {
            return Ok(None);
        }
        Ok(self.merge_projection_stored(manifest)?.and_then(
            |(epoch, version, stored_layout, root)| {
                (epoch == manifest.epoch
                    && version == manifest.version
                    && stored_layout == layout())
                .then(|| serde_json::from_str(&root).ok())
                .flatten()
            },
        ))
    }

    /// Write the projection of `doc` at `manifest`'s version. When the stored root is the one this
    /// engine last recorded, only the chunks written since then are rebuilt — their leaves, the
    /// interiors grouping them and the root; otherwise every page is.
    pub(super) fn merge_projection_write(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
    ) -> Result<(), StorageError> {
        if manifest.kind != MergeFieldKind::Text {
            return Ok(());
        }
        let stored = self.merge_projection_stored(manifest)?;
        let superseded = stored
            .as_ref()
            .and_then(|(_, _, _, root)| serde_json::from_str::<TextRoot>(root).ok());
        let current = stored
            .as_ref()
            .is_some_and(|(epoch, version, stored_layout, _)| {
                *epoch == manifest.epoch
                    && stored_layout == layout()
                    && doc.projected_at() == Some(*version)
            });
        let store = StoredPages::new(self, manifest);
        let mut pages = HashMap::new();
        let mut located = Located::default();
        let mut full = true;
        let root = doc.with_materialized_engine(MergeFieldKind::Text, |engine| {
            let materialized = engine.materialized();
            let scalars = |start: usize, count: usize| {
                materialized
                    .text_scalars(ROOT, start)
                    .into_iter()
                    .flatten()
                    .take(count)
                    .collect::<Vec<_>>()
            };
            match (
                superseded.as_ref().filter(|_| current),
                materialized.text_written_chunks(ROOT).flatten(),
            ) {
                (Some(previous), Some(chunks)) => {
                    full = false;
                    TextRoot::update(previous, &store, &chunks, scalars, &mut pages, &mut located)
                }
                _ => TextRoot::build(
                    &materialized.text_chunks(ROOT).unwrap_or_default(),
                    scalars,
                    &mut pages,
                    &mut located,
                ),
            }
        })?;
        #[cfg(test)]
        PAGE_WRITES.with(|count| count.set(count.get() + pages.len()));
        let named = StoredPages {
            fresh: Some(&pages),
            ..StoredPages::new(self, manifest)
        };
        let kept: HashSet<[u8; 32]> = root.digests(&named)?.into_iter().collect();
        self.merge_projection_release(&store, superseded, &kept)?;
        self.merge_projection_index(&store, &located, full)?;
        for (digest, bytes) in pages {
            let mut params = store.key();
            params.push(Value::Blob(digest.to_vec()));
            params.push(Value::Blob(bytes));
            self.driver
                .execute(sql::merge_state::WRITE_PROJECTION_PAGE, params)?;
        }
        self.driver.execute(
            sql::merge_state::WRITE_PROJECTION_ROOT,
            vec![
                text_value(self.identity_key),
                text_value(&manifest.table),
                text_value(&manifest.row_id),
                text_value(&manifest.field),
                text_value(ROOT),
                Value::from_i64(manifest.epoch),
                Value::from_i64(manifest.version),
                text_value(layout()),
                manifest
                    .accepted_cursor
                    .as_deref()
                    .map_or(Value::Null, text_value),
                text_value(&serde_json::to_string(&root).map_err(|error| {
                    StorageError::Unsatisfiable(format!("projection root encoding: {error}"))
                })?),
            ],
        )?;
        doc.text_projected(manifest.version)
    }

    /// The superseded root's pages this root no longer names go with it. A root whose pages
    /// cannot all be read (corrupt or already swept) leaves its unreadable remainder to a later
    /// rebuild rather than failing the commit.
    fn merge_projection_release(
        &self,
        store: &StoredPages<'_, '_>,
        superseded: Option<TextRoot>,
        kept: &HashSet<[u8; 32]>,
    ) -> Result<(), StorageError> {
        let released = superseded
            .map(|root| root.digests(store).unwrap_or_default())
            .unwrap_or_default();
        for digest in released.into_iter().filter(|digest| !kept.contains(digest)) {
            let mut params = store.key();
            params.push(Value::Blob(digest.to_vec()));
            self.driver
                .execute(sql::merge_state::DELETE_PROJECTION_PAGE, params)?;
        }
        Ok(())
    }

    /// The insertion index follows the chunks: a full build replaces all of it, an update the
    /// rows of the chunks it rebuilt or dropped.
    fn merge_projection_index(
        &self,
        store: &StoredPages<'_, '_>,
        located: &Located,
        full: bool,
    ) -> Result<(), StorageError> {
        if full {
            self.driver
                .execute(sql::merge_state::DELETE_PROJECTION_INDEX_FIELD, store.key())?;
        } else {
            for label in located.rebuilt.iter().chain(&located.dropped) {
                let mut params = store.key();
                params.push(text_value(label));
                self.driver
                    .execute(sql::merge_state::DELETE_PROJECTION_INDEX_LABEL, params)?;
            }
        }
        for (label, insert, start, leaf) in &located.starts {
            let mut params = store.key();
            params.push(text_value(insert));
            params.push(Value::from_i64(i64::from(*start)));
            params.push(text_value(label));
            params.push(Value::from_i64(i64::try_from(*leaf).unwrap_or(i64::MAX)));
            self.driver
                .execute(sql::merge_state::WRITE_PROJECTION_INDEX, params)?;
        }
        Ok(())
    }
}
