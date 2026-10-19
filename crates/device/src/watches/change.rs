//! What one commit changed, at the granularity the readers can use. A table in `tables` changed
//! wholesale and has no entry in `rows`, which a reader of either relies on; a row in `rows` maps
//! to its after image, or `None` when no image is known: it was deleted, or only its unindexed
//! local fields or merge history moved.

use std::collections::{BTreeMap, BTreeSet};

use binding::WatchChange;
use value::Value;

#[derive(Default)]
pub(crate) struct Change {
    pub(crate) tables: BTreeSet<String>,
    pub(crate) rows: BTreeMap<String, BTreeMap<String, Option<Value>>>,
    /// The rows of `rows` whose change was only to these collaborative fields, which moves none of
    /// their index keys: a reader that read none of the fields reads the row as it stood.
    pub(crate) fields: BTreeMap<String, BTreeMap<String, BTreeSet<String>>>,
}

impl Change {
    pub(crate) fn decode(change: WatchChange) -> Self {
        let mut decoded = Self::default();
        decoded.tables.extend(change.tables);
        for row in change.rows {
            decoded.row(
                &row.table,
                row.id,
                row.doc,
                row.fields.map(|fields| fields.into_iter().collect()),
            );
        }
        decoded
    }

    pub(crate) fn wholesale(&mut self, table: &str) {
        self.tables.insert(table.to_owned());
        self.rows.remove(table);
        self.fields.remove(table);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.rows.is_empty()
    }

    /// Records a changed row: `fields` names the collaborative fields that alone changed, and is
    /// left out for a change to the row as a whole, which a later field change never narrows. A
    /// known after image is kept over a later imageless change to the same row: testing a stale
    /// image against a scan can only over-approximate, dropping it could miss the scan entirely.
    pub(crate) fn row(
        &mut self,
        table: &str,
        id: String,
        document: Option<Value>,
        fields: Option<BTreeSet<String>>,
    ) {
        if self.tables.contains(table) {
            return;
        }
        let rows = self.rows.entry(table.to_owned()).or_default();
        let known = rows.contains_key(&id);
        if document.is_some() || !known {
            rows.insert(id.clone(), document);
        }
        let narrowed = self.fields.entry(table.to_owned()).or_default();
        let held = narrowed.get(&id).cloned();
        match fields {
            Some(fields) if !(known && held.is_none()) => {
                let mut all = held.unwrap_or_default();
                all.extend(fields);
                narrowed.insert(id, all);
            }
            _ => {
                narrowed.remove(&id);
            }
        }
        if narrowed.is_empty() {
            self.fields.remove(table);
        }
    }
}
