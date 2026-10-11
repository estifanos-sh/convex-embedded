//! A root text field's paged projection, persisted beside its history: the field's rendered copy,
//! which a row read reads page by page, and what a search index reads for what an edit changed.
//!
//! The projection is written through in the transaction that stages the field at a new manifest
//! version, so a rollback drops it together with the manifest. Its root names the scope it was
//! derived for — manifest version and layout — and an edit builds on it only while both still
//! hold; anything else rebuilds every page. Pages are content addressed
//! within their field: a version that changes one leaf writes that leaf, its interior page and a
//! root, and the pages the superseded root named and the new one does not are deleted with it.

use std::cell::RefCell;
use std::rc::Rc;

use merge::hash::HashMap;
use merge::protocol::Address;

use super::{StorageError, Txn};
use crate::field::{changes, Located, MergeField, PageStore, TextRoot};
use crate::keyspace::key::Key;
use crate::keyspace::merge::Place;
use crate::types::{MergeFieldKind, MergeFieldManifest};

/// Which text of a field a projection serves.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Projected {
    /// A root text field's own text.
    Root,
}

impl Projected {
    /// The root row's container column: empty for the root, else the container's identity.
    fn key(self) -> String {
        match self {
            Self::Root => String::new(),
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
    /// The key the text's pages are filed under, made at the first page read and kept for the
    /// rest, so a read of many pages builds it once.
    pages: RefCell<Option<Key>>,
}

impl<'a, 'txn> StoredPages<'a, 'txn> {
    pub(crate) fn new(
        txn: &'a Txn<'txn>,
        manifest: &'a MergeFieldManifest,
        text: Projected,
    ) -> Self {
        let scope = match text {
            Projected::Root => manifest.field.clone(),
        };
        Self {
            txn,
            manifest,
            scope,
            fresh: None,
            pages: RefCell::new(None),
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
    fn read(&self, digest: &[u8; 32]) -> Result<Option<Rc<[u8]>>, StorageError> {
        if let Some(page) = self.fresh.and_then(|fresh| fresh.get(digest)) {
            return Ok(Some(Rc::from(page.as_slice())));
        }
        let identity = self.txn.identity_key.read();
        Ok(self
            .txn
            .driver
            .keys(&mut |keys| keys.projection_page_read(self.place(&identity), digest))?
            .map(Rc::from))
    }

    fn read_into(&self, digest: &[u8; 32], out: &mut Vec<u8>) -> Result<bool, StorageError> {
        if let Some(page) = self.fresh.and_then(|fresh| fresh.get(digest)) {
            out.clear();
            out.extend_from_slice(page);
            return Ok(true);
        }
        let mut pages = self.pages.borrow_mut();
        if pages.is_none() {
            let identity = self.txn.identity_key.read();
            *pages = Some(
                self.txn
                    .driver
                    .keys(&mut |keys| keys.projection_pages_key(self.place(&identity)))?,
            );
        }
        let Some(key) = pages.as_mut() else {
            return Ok(false);
        };
        self.txn
            .driver
            .keys(&mut |keys| keys.projection_page_copy(key, digest, out))
    }
}

type StoredRoot = (i64, String, String);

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

    /// The projection root of `manifest`'s text `text` at exactly its version and the
    /// current layout, or `None` when there is none that still describes it.
    pub(super) fn merge_projection_root(
        &self,
        manifest: &MergeFieldManifest,
        text: Projected,
    ) -> Result<Option<TextRoot>, StorageError> {
        // Only a root text field keeps a projection.
        if !matches!(
            (manifest.kind, text),
            (MergeFieldKind::Text, Projected::Root)
        ) {
            return Ok(None);
        }
        Ok(self.merge_projection_stored(manifest, text)?.and_then(
            |(version, stored_layout, root)| {
                (version == manifest.version && stored_layout == layout())
                    .then(|| TextRoot::decode(&root))
                    .flatten()
            },
        ))
    }

    /// Records that `doc`, hydrated at `manifest`'s version, is the text the stored projection
    /// describes when its root is current, so the next edit updates the projection from that root
    /// rather than building it whole.
    pub(super) fn merge_projection_adopt(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
    ) -> Result<(), StorageError> {
        if self
            .merge_projection_root(manifest, Projected::Root)?
            .is_some()
        {
            doc.text_projected(manifest.kind, &[Address::Root], manifest.version)?;
        }
        Ok(())
    }

    /// Write the projection of a root text `doc` at `manifest`'s version, answering what its
    /// update changed ([`changes`]) when a search index over the text, `searched`, reads it;
    /// `None` is a text built whole, whose every word a search index must read again. A
    /// projection already at the version stands, and changed nothing.
    pub(super) fn merge_projection_write(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
        searched: bool,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let changed = if self
            .merge_projection_root(manifest, Projected::Root)?
            .is_some()
        {
            Some(Vec::new())
        } else {
            self.merge_projection_text(manifest, doc, Address::Root, Projected::Root, searched)?
        };
        doc.text_projected(manifest.kind, &[Address::Root], manifest.version)?;
        Ok(changed)
    }

    /// Write the projection of text `container` of `doc`. When the stored root is the one this
    /// engine last recorded, only the chunks written since then are rebuilt — their leaves, the
    /// interiors grouping them and the root; otherwise every page is.
    fn merge_projection_text(
        &self,
        manifest: &MergeFieldManifest,
        doc: &MergeField,
        container: Address,
        text: Projected,
        searched: bool,
    ) -> Result<Option<Vec<(String, String)>>, StorageError> {
        let stored = self.merge_projection_stored(manifest, text)?;
        let superseded = stored
            .as_ref()
            .and_then(|(_, _, root)| TextRoot::decode(root));
        let current = stored.as_ref().is_some_and(|(version, stored_layout, _)| {
            stored_layout == layout() && doc.projected_at() == Some(*version)
        });
        let store = StoredPages::new(self, manifest, text);
        let mut pages = HashMap::default();
        let mut located = Located::default();
        let mut full = true;
        let mut changed = None;
        let root = doc.with_materialized_engine(manifest.kind, |engine| {
            let materialized = engine.materialized();
            let scalars = |start: usize, count: usize| {
                let read = materialized
                    .text_scalars(container, start)
                    .into_iter()
                    .flatten()
                    .take(count)
                    .collect::<Vec<_>>();
                read
            };
            match (
                superseded.as_ref().filter(|_| current),
                materialized.text_projection_changes(container).flatten(),
            ) {
                (Some(previous), Some(edits)) => {
                    let root = TextRoot::update(
                        previous,
                        &store,
                        &edits,
                        scalars,
                        &mut pages,
                        &mut located,
                    )?;
                    full = located.whole;
                    if !full {
                        changed = Some(if searched {
                            changes(&located.windows, &store, &scalars)?
                        } else {
                            Vec::new()
                        });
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
        self.merge_projection_release(&store, &located.released, full)?;
        let root = root.encode();
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            for (digest, bytes) in std::mem::take(&mut pages) {
                keys.projection_page_write(store.place(&identity), &digest, bytes)?;
            }
            keys.projection_root_write(
                Place {
                    identity: &identity,
                    table: &manifest.table,
                    row: &manifest.row_id,
                    field: &manifest.field,
                },
                &text.key(),
                (manifest.version, layout(), &root),
            )?;
            Ok(())
        })?;
        Ok(changed)
    }

    /// The value the root text `manifest` names renders at its version, read from its
    /// projection's pages: a plain text its string, a rich one `{ text, marks }`.
    pub(super) fn merge_projection_value(
        &self,
        manifest: &MergeFieldManifest,
        shape: Option<&value::Value>,
    ) -> Result<value::Value, StorageError> {
        let root = self
            .merge_projection_root(manifest, Projected::Root)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(format!(
                    "{}.{} of {} has no rendered value at its version",
                    manifest.table, manifest.field, manifest.row_id
                ))
            })?;
        if root.is_empty() {
            return Ok(crate::field::empty_shaped(manifest.kind, shape));
        }
        let rich = shape.is_some_and(|shape| {
            shape.get("kind").and_then(value::Value::as_str) == Some("text")
                && shape.get("marks").and_then(value::Value::as_bool) == Some(true)
        });
        root.rendered(&StoredPages::new(self, manifest, Projected::Root), rich)
    }

    /// An update deletes the pages its superseded root named and its own does not; a text built
    /// whole replaces every page filed under it, so no superseded page is read.
    fn merge_projection_release(
        &self,
        store: &StoredPages<'_, '_>,
        released: &[[u8; 32]],
        full: bool,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            if full {
                keys.projection_pages_clear(store.place(&identity))?;
            } else {
                for digest in released {
                    keys.projection_page_delete(store.place(&identity), digest)?;
                }
            }
            Ok(())
        })
    }
}
