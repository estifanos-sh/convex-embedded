//! A text's paged projection, persisted beside its field's history: a root text field's, and
//! each text container of a paged document's.
//!
//! The projection is written through in the transaction that stages the field at a new manifest
//! version, so a rollback drops it together with the manifest. Its root names the scope it was
//! derived for — epoch, manifest version and layout — and a read uses it only while all three
//! still hold; anything else falls back to hydrating the history. Pages are content addressed
//! within their field: a version that changes one leaf writes that leaf, its interior page and a
//! root, and the pages the superseded root named and the new one does not are deleted with it.

use std::collections::HashMap;

use super::{text_value, StorageError, Txn, Value};
use crate::field::{Located, MergeField, PageStore, TextRoot};
use crate::sql;
use crate::types::{MergeFieldKind, MergeFieldManifest};

/// Which text of a field a projection serves.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Projected {
    /// A root text field's own text.
    Root,
    /// One text container of a paged document, by its identity.
    Container(merge::ContainerId),
}

impl Projected {
    /// The root row's container column: empty for the root, else the container's identity.
    fn key(self) -> String {
        match self {
            Self::Root => String::new(),
            Self::Container(container) => merge::bytes::hex(container.operation().as_bytes()),
        }
    }
}

/// The layout a root was written in: the storage binding contract, which moves with every change
/// to the code that renders the pages. A root in any other layout is stale.
fn layout() -> &'static str {
    crate::contract::CURRENT_STORAGE_BINDING_CONTRACT_ID
}

/// One text's projection pages, read by digest.
pub(crate) struct StoredPages<'a, 'txn> {
    txn: &'a Txn<'txn>,
    manifest: &'a MergeFieldManifest,
    /// The field a page is filed under: the field itself for its root text, and the field and a
    /// container's identity for each text of a paged document, so no two texts share a page or
    /// an insertion index row.
    scope: String,
    /// Pages written in this transaction but not yet flushed, read before the table.
    fresh: Option<&'a HashMap<[u8; 32], Vec<u8>>>,
}

impl<'a, 'txn> StoredPages<'a, 'txn> {
    pub(crate) fn new(
        txn: &'a Txn<'txn>,
        manifest: &'a MergeFieldManifest,
        text: Projected,
    ) -> Self {
        let scope = match text {
            Projected::Root => manifest.field.clone(),
            Projected::Container(_) => format!("{}#{}", manifest.field, text.key()),
        };
        Self {
            txn,
            manifest,
            scope,
            fresh: None,
        }
    }

    fn key(&self) -> Vec<Value> {
        vec![
            text_value(self.txn.identity_key),
            text_value(&self.manifest.table),
            text_value(&self.manifest.row_id),
            text_value(&self.scope),
        ]
    }
}

impl PageStore for StoredPages<'_, '_> {
    fn read(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        if let Some(page) = self.fresh.and_then(|fresh| fresh.get(digest)) {
            return Some(page.clone());
        }
        #[cfg(feature = "testkit")]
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
        #[cfg(feature = "testkit")]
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

#[cfg(feature = "testkit")]
thread_local! {
    /// Projection pages read from the table, so cost gates count pages rather than time.
    pub static PAGE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Bytes of projection pages read from the table.
    pub static PAGE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Projection pages built by writes.
    pub static PAGE_WRITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Fields hydrated from their history.
    pub static HYDRATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Reads served only by hydration, so a test can compare both paths.
    pub static PAGED_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a read may be answered from a paged projection.
pub(super) fn paged_reads() -> bool {
    #[cfg(feature = "testkit")]
    if PAGED_OFF.with(std::cell::Cell::get) {
        return false;
    }
    true
}

type StoredRoot = (i64, i64, String, String);

impl Txn<'_> {
    fn merge_projection_stored(
        &self,
        manifest: &MergeFieldManifest,
        text: Projected,
    ) -> Result<Option<StoredRoot>, StorageError> {
        self.driver.run_row(
            sql::merge_state::READ_PROJECTION_ROOT,
            vec![
                text_value(self.identity_key),
                text_value(&manifest.table),
                text_value(&manifest.row_id),
                text_value(&manifest.field),
                text_value(text.key()),
            ],
            |row| Ok((row.int(0)?, row.int(1)?, row.text(2)?, row.text(3)?)),
        )
    }

    /// The projection root of `manifest`'s text `text` at exactly its epoch, version and the
    /// current layout, or `None` when there is none that still describes it.
    pub(super) fn merge_projection_root(
        &self,
        manifest: &MergeFieldManifest,
        text: Projected,
    ) -> Result<Option<TextRoot>, StorageError> {
        if !self.merge_projects(manifest, text)? {
            return Ok(None);
        }
        Ok(self.merge_projection_stored(manifest, text)?.and_then(
            |(epoch, version, stored_layout, root)| {
                (epoch == manifest.epoch
                    && version == manifest.version
                    && stored_layout == layout())
                .then(|| serde_json::from_str(&root).ok())
                .flatten()
            },
        ))
    }

    /// Whether `manifest`'s field keeps a projection of `text`: a root text field of its root, a
    /// paged document of each of its texts.
    fn merge_projects(
        &self,
        manifest: &MergeFieldManifest,
        text: Projected,
    ) -> Result<bool, StorageError> {
        Ok(match (manifest.kind, text) {
            (MergeFieldKind::Text, Projected::Root) => true,
            (MergeFieldKind::Doc, Projected::Container(_)) => {
                self.merge_paged(&manifest.table, &manifest.field)?
            }
            _ => false,
        })
    }

    /// Write the projections of `doc` at `manifest`'s version: a root text field's text, or every
    /// active text of a paged document.
    pub(super) fn merge_projection_write(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
    ) -> Result<(), StorageError> {
        let texts = match manifest.kind {
            MergeFieldKind::Text => vec![(String::new(), Projected::Root)],
            MergeFieldKind::Doc if self.merge_paged(&manifest.table, &manifest.field)? => doc
                .with_materialized_engine(manifest.kind, |engine| {
                    Ok(engine
                        .materialized()
                        .texts()
                        .into_iter()
                        .map(|(name, identity)| (name.to_owned(), Projected::Container(identity)))
                        .collect())
                })?,
            _ => return Ok(()),
        };
        for (container, text) in &texts {
            self.merge_projection_text(manifest, doc, container, *text)?;
        }
        let names = texts.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        doc.text_projected(manifest.kind, &names, manifest.version)
    }

    /// Write the projection of text `container` of `doc`. When the stored root is the one this
    /// engine last recorded, only the chunks written since then are rebuilt — their leaves, the
    /// interiors grouping them and the root; otherwise every page is.
    fn merge_projection_text(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
        container: &str,
        text: Projected,
    ) -> Result<(), StorageError> {
        let stored = self.merge_projection_stored(manifest, text)?;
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
        let store = StoredPages::new(self, manifest, text);
        let mut pages = HashMap::new();
        let mut located = Located::default();
        let mut full = true;
        let root = doc.with_materialized_engine(manifest.kind, |engine| {
            let materialized = engine.materialized();
            let scalars = |start: usize, count: usize| {
                materialized
                    .text_scalars(container, start)
                    .into_iter()
                    .flatten()
                    .take(count)
                    .collect::<Vec<_>>()
            };
            match (
                superseded.as_ref().filter(|_| current),
                materialized.text_written_chunks(container).flatten(),
            ) {
                (Some(previous), Some(chunks)) => {
                    full = false;
                    TextRoot::update(previous, &store, &chunks, scalars, &mut pages, &mut located)
                }
                _ => TextRoot::build(
                    &materialized.text_chunks(container).unwrap_or_default(),
                    scalars,
                    &mut pages,
                    &mut located,
                ),
            }
        })?;
        #[cfg(feature = "testkit")]
        PAGE_WRITES.with(|count| count.set(count.get() + pages.len()));
        let named = StoredPages {
            fresh: Some(&pages),
            ..StoredPages::new(self, manifest, text)
        };
        // A superseded root whose pages cannot be read (corrupt or already swept) leaves them to
        // a later rebuild rather than failing the commit.
        let released = superseded
            .and_then(|previous| root.released(&previous, &store, &named).ok())
            .unwrap_or_default();
        self.merge_projection_release(&store, released)?;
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
                text_value(text.key()),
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
        Ok(())
    }

    /// The superseded root's pages this root no longer names go with it.
    fn merge_projection_release(
        &self,
        store: &StoredPages<'_, '_>,
        released: Vec<[u8; 32]>,
    ) -> Result<(), StorageError> {
        for digest in released {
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
