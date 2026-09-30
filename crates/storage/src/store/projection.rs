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

use super::{StorageError, Txn};
use crate::field::{changes, Located, MergeField, PageStore, TextRoot};
use crate::keyspace::merge::Place;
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

    fn place<'k>(&'k self, identity: &'k str) -> Place<'k> {
        Place {
            identity,
            table: &self.manifest.table,
            row: &self.manifest.row_id,
            field: &self.scope,
        }
    }
}

impl PageStore for StoredPages<'_, '_> {
    fn read(&self, digest: &[u8; 32]) -> Option<Vec<u8>> {
        if let Some(page) = self.fresh.and_then(|fresh| fresh.get(digest)) {
            return Some(page.clone());
        }
        #[cfg(feature = "testkit")]
        PAGE_READS.with(|reads| reads.set(reads.get() + 1));
        let identity = self.txn.identity_key.read();
        let page = self
            .txn
            .driver
            .keys(&mut |keys| keys.projection_page_read(self.place(&identity), digest))
            .ok()
            .flatten();
        #[cfg(feature = "testkit")]
        PAGE_BYTES.with(|bytes| bytes.set(bytes.get() + page.as_ref().map_or(0, Vec::len)));
        page
    }

    fn locate(&self, insert: &str, offset: u16) -> Option<(String, usize)> {
        let identity = self.txn.identity_key.read();
        self.txn
            .driver
            .keys(&mut |keys| {
                keys.projection_index_locate(self.place(&identity), insert, i64::from(offset))
            })
            .ok()
            .flatten()
            .map(|(label, leaf)| (label, usize::try_from(leaf).unwrap_or(usize::MAX)))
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
#[cfg(feature = "testkit")]
pub(super) fn paged_reads() -> bool {
    !PAGED_OFF.with(std::cell::Cell::get)
}

/// Whether a read may be answered from a paged projection.
#[cfg(not(feature = "testkit"))]
pub(super) const fn paged_reads() -> bool {
    true
}

type StoredRoot = (i64, i64, String, String);

impl Txn<'_> {
    fn merge_projection_stored(
        &self,
        manifest: &MergeFieldManifest,
        text: Projected,
    ) -> Result<Option<StoredRoot>, StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.projection_root_read(
                Place {
                    identity: &identity,
                    table: &manifest.table,
                    row: &manifest.row_id,
                    field: &manifest.field,
                },
                &text.key(),
            )
        })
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
                .then(|| TextRoot::decode(&root))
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
    ///
    /// With `searched`, a root text's update also answers what it changed ([`changes`]); `None`
    /// is a text built whole, whose every word a search index must read again.
    pub(super) fn merge_projection_write(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
        searched: bool,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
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
            _ => return Ok(None),
        };
        let mut changed = None;
        for (container, text) in &texts {
            changed = self.merge_projection_text(manifest, doc, container, *text, searched)?;
        }
        let names = texts.into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        doc.text_projected(manifest.kind, &names, manifest.version)?;
        Ok(changed)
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
        searched: bool,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let stored = self.merge_projection_stored(manifest, text)?;
        let superseded = stored
            .as_ref()
            .and_then(|(_, _, _, root)| TextRoot::decode(root));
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
        let mut changed = None;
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
                    let root = TextRoot::update(
                        previous,
                        &store,
                        &chunks,
                        scalars,
                        &mut pages,
                        &mut located,
                    )?;
                    if searched {
                        changed = changes(&located.previous, &chunks, &store, &scalars)?;
                    }
                    Ok(root)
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
        self.merge_projection_release(&store, &released)?;
        self.merge_projection_index(&store, &located, full)?;
        let root = root.encode();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for (digest, bytes) in std::mem::take(&mut pages) {
                keys.projection_page_write(store.place(&identity), &digest, bytes);
            }
            keys.projection_root_write(
                Place {
                    identity: &identity,
                    table: &manifest.table,
                    row: &manifest.row_id,
                    field: &manifest.field,
                },
                &text.key(),
                (manifest.epoch, manifest.version, layout(), &root),
            );
            Ok(())
        })?;
        Ok(changed)
    }

    /// The superseded root's pages this root no longer names go with it.
    fn merge_projection_release(
        &self,
        store: &StoredPages<'_, '_>,
        released: &[[u8; 32]],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for digest in released {
                keys.projection_page_delete(store.place(&identity), digest);
            }
            Ok(())
        })
    }

    /// The insertion index follows the chunks: a full build replaces all of it, an update the
    /// rows of the chunks it rebuilt or dropped.
    fn merge_projection_index(
        &self,
        store: &StoredPages<'_, '_>,
        located: &Located,
        full: bool,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            let place = store.place(&identity);
            if full {
                keys.projection_index_clear(place);
            } else {
                for label in located.rebuilt.iter().chain(&located.dropped) {
                    keys.projection_index_label_delete(place, label)?;
                }
            }
            for (label, insert, start, leaf) in &located.starts {
                keys.projection_index_write(
                    place,
                    insert,
                    i64::from(*start),
                    label,
                    i64::try_from(*leaf).unwrap_or(i64::MAX),
                );
            }
            Ok(())
        })
    }
}
