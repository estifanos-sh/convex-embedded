//! One retained hosted result read back over the store (docs/spec/queries/watches.yaml, Overlay):
//! whether it answers a watch over the run's own value, and the value it answers, each row and id
//! it names translated to the device's.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use storage::walk::Walk;
use storage::{
    EmbeddedStore, IdMappingContent, Locus, ResultEntry, RowKey, StorageError, TablePlacement,
};
use value::{Object, Tag, Value, Writer};

use crate::handlers::rows;
use crate::handlers::tracker::{Copied, Docs};

/// The local row a hosted id names, and whether the device deleted it.
#[derive(Clone)]
struct Local {
    id: Arc<str>,
    deleted: bool,
}

/// Whether the result answers over the run's value, whether every id it names is one of its
/// rows (`covered`), and whether the run returned a row of this device's own write (`own`).
pub(super) struct Coverage {
    pub(super) retained: bool,
    pub(super) covered: bool,
    pub(super) own: bool,
}

/// What reading one retained result back keeps while the store holds it at one digest: whether
/// its rows cover its skeleton, and the local row each of its rows maps to, read once and again
/// only for a row a write of this device reached since. Rows are named by their place among the
/// result's, never by a copy of their ids.
pub(super) struct Readback {
    covered: bool,
    /// Each row's mapping, by its place; a row the result names again keeps its first place's.
    locals: Vec<Option<Local>>,
    places: Vec<u32>,
    /// Sorted by local id, for the binary search a write since reaches its row by.
    hosted: Vec<u32>,
    /// The mapped local ids the device deleted, and the rows no mapping names.
    deleted: BTreeSet<String>,
    unmapped: usize,
    /// docs/spec/queries/watches.yaml, Unreturned
    edited: BTreeSet<String>,
    fresh: bool,
}

fn named(entry: &ResultEntry, place: u32) -> (&str, &str) {
    entry
        .rows
        .get(place as usize)
        .map_or(("", ""), |row| (row.table.as_str(), row.row_id.as_str()))
}

impl Readback {
    pub(super) fn new(entry: &ResultEntry, store: &EmbeddedStore) -> Result<Self, StorageError> {
        let count = u32::try_from(entry.rows.len())
            .map_err(|_| invariant("a retained result holds more rows than a place names"))?;
        let mut places: Vec<u32> = (0..count).collect();
        places.sort_by(|left, right| {
            named(entry, *left)
                .cmp(&named(entry, *right))
                .then(left.cmp(right))
        });
        places.dedup_by(|later, first| named(entry, *later) == named(entry, *first));
        let mut reading = Self {
            covered: false,
            locals: vec![None; entry.rows.len()],
            places,
            hosted: Vec::new(),
            deleted: BTreeSet::new(),
            unmapped: 0,
            edited: BTreeSet::new(),
            fresh: true,
        };
        if entry.withheld {
            reading.edited = store
                .remote()
                .doc()
                .withheld(&entry.key)?
                .into_iter()
                .map(|row| row.document_id)
                .collect();
        }
        for at in 0..reading.places.len() {
            let place = reading.places[at];
            let (table, id) = named(entry, place);
            let local = mapped(store, table, id)?;
            reading.file(local.as_ref(), true);
            reading.locals[place as usize] = local;
        }
        reading.index();
        let paths: BTreeSet<&str> = entry.rows.iter().map(|row| row.path.as_str()).collect();
        reading.covered = !uncovered(&entry.skeleton, &mut String::new(), &paths);
        Ok(reading)
    }

    fn id(&self, place: u32) -> Option<&str> {
        self.locals
            .get(place as usize)?
            .as_ref()
            .map(|local| &*local.id)
    }

    fn index(&mut self) {
        let mut hosted: Vec<u32> = self
            .places
            .iter()
            .copied()
            .filter(|place| self.id(*place).is_some())
            .collect();
        hosted.sort_by(|left, right| self.id(*left).cmp(&self.id(*right)));
        self.hosted = hosted;
    }

    fn mapping(&self, id: &str) -> &[u32] {
        let from = self
            .hosted
            .partition_point(|place| self.id(*place) < Some(id));
        let to = self
            .hosted
            .partition_point(|place| self.id(*place) <= Some(id));
        self.hosted.get(from..to).unwrap_or_default()
    }

    fn holds(&self, id: &str) -> bool {
        !self.mapping(id).is_empty()
    }

    fn local(&self, entry: &ResultEntry, table: &str, id: &str) -> Option<&Option<Local>> {
        let at = self
            .places
            .binary_search_by(|place| named(entry, *place).cmp(&(table, id)))
            .ok()?;
        self.locals.get(*self.places.get(at)? as usize)
    }

    /// Counts `local` as the mapping of a row, or stops counting it (`held` false).
    fn file(&mut self, local: Option<&Local>, held: bool) {
        let Some(local) = local else {
            self.unmapped = if held {
                self.unmapped + 1
            } else {
                self.unmapped.saturating_sub(1)
            };
            return;
        };
        if !held {
            self.deleted.remove(&*local.id);
        } else if local.deleted {
            self.deleted.insert(local.id.to_string());
        }
    }

    /// Reads again the mapping of each row among `moved`, the rows the device wrote since.
    pub(super) fn touch(
        &mut self,
        entry: &ResultEntry,
        store: &EmbeddedStore,
        (moved, withheld): (&[RowKey], &[String]),
    ) -> Result<(), StorageError> {
        if entry.withheld {
            self.edited.extend(withheld.iter().cloned());
        }
        let mut reached = Vec::new();
        for row in moved {
            reached.extend_from_slice(self.mapping(&row.document_id));
        }
        for place in &reached {
            let (table, id) = named(entry, *place);
            let local = mapped(store, table, id)?;
            let held = self
                .locals
                .get_mut(*place as usize)
                .and_then(|held| std::mem::replace(held, local.clone()));
            self.file(held.as_ref(), false);
            self.file(local.as_ref(), true);
        }
        if !reached.is_empty() {
            self.index();
            self.fresh = true;
        }
        Ok(())
    }

    /// The local ids its rows map to, once they changed since last asked.
    pub(super) fn heard(&mut self) -> Option<Vec<Arc<str>>> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        Some(
            self.locals
                .iter()
                .filter_map(|local| local.as_ref().map(|local| Arc::clone(&local.id)))
                .collect(),
        )
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn moved(&mut self, store: &EmbeddedStore) -> Result<bool, StorageError> {
        let mut held = Vec::new();
        for id in &self.edited {
            if hold(store, id)? == Hold::Free {
                held.push(id.clone());
            }
        }
        for id in held {
            self.edited.remove(&id);
        }
        Ok(!self.edited.is_empty() || !self.deleted.is_empty())
    }

    /// Whether this result answers over the run that read with `foreign` and `misses` and returned
    /// `value`: a read the local store could not answer defers to it; otherwise the run's value
    /// stands when a covered result agrees with it row for row, or when an uncovered one shows no
    /// local edit worth keeping.
    pub(super) fn stands(
        &self,
        store: &EmbeddedStore,
        edits: &mut Edits,
        (foreign, misses): (bool, &[String]),
        value: &Value,
    ) -> Result<Coverage, StorageError> {
        let returned = edits.returned(store, value)?;
        let agrees = if self.covered {
            self.unmapped == 0
                && self.every_kept(store, edits)?
                && edits.every_returned(|id| !self.holds(id))
        } else {
            !self.deleted.is_empty() || returned
        };
        edits.forget();
        let foreign = foreign || misses.iter().any(|id| !self.deleted.contains(id));
        Ok(Coverage {
            retained: foreign || !agrees,
            covered: !self.hosted.is_empty() && self.covered,
            own: returned,
        })
    }

    /// Whether every row of the result the run did not return is a local edit.
    fn every_kept(&self, store: &EmbeddedStore, edits: &mut Edits) -> Result<bool, StorageError> {
        for id in self.hosted.iter().filter_map(|place| self.id(*place)) {
            if !edits.output(id) && !edits.edited(store, id, false)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether each row a watch's runs read or returned is a local edit ([`edited`]), kept between its
/// runs: a row is asked of the store once, then again only once a write of this device reaches it,
/// or while it is an edit, so a rerun that reads R rows of which Δ were written asks of those Δ
/// and the edits, never of all R; the rows it starts or stops holding are filed with the
/// watches as they change, never as a copy of all R.
#[derive(Default)]
pub(super) struct Edits {
    /// The partition the answers were read in.
    partition: Option<String>,
    /// By local id: what the store answered, `None` once a write reaches the row, and whether the
    /// current run returned it.
    rows: FxHashMap<Arc<str>, Edit>,
    pass: u32,
    /// The rows it started (`true`) or stopped holding since the watches last filed them, in order.
    filings: Vec<(Arc<str>, bool)>,
}

#[derive(Clone, Copy)]
struct Edit {
    hold: Option<Hold>,
    pass: u32,
    output: bool,
}

impl Edits {
    /// Starts a run's reading in `partition`, asking the rows `moved` again.
    pub(super) fn refresh(&mut self, partition: &str, moved: &[RowKey]) {
        if self.partition.as_deref() != Some(partition) {
            self.partition = Some(partition.to_owned());
            self.filings
                .extend(self.rows.drain().map(|(id, _)| (id, false)));
        }
        for row in moved {
            if let Some(edit) = self.rows.get_mut(row.document_id.as_str()) {
                edit.hold = None;
            }
        }
        self.pass = self.pass.wrapping_add(1);
    }

    pub(super) fn heard(&self) -> impl Iterator<Item = &str> {
        self.rows.keys().map(|id| &**id)
    }

    pub(super) fn filed(&mut self) -> std::vec::Drain<'_, (Arc<str>, bool)> {
        self.filings.drain(..)
    }

    /// How the device holds the row `id`, `output` when the run returned it.
    fn held(
        &mut self,
        store: &EmbeddedStore,
        id: &str,
        output: bool,
    ) -> Result<Hold, StorageError> {
        let pass = self.pass;
        let known = self.rows.get_mut(id).map(|edit| {
            if edit.pass != pass {
                edit.pass = pass;
                edit.output = false;
            }
            edit.output |= output;
            edit.hold
        });
        if known == Some(Some(Hold::Free)) {
            return Ok(Hold::Free);
        }
        let hold = hold(store, id)?;
        let row = self.rows.get_key_value(id).map(|(row, _)| Arc::clone(row));
        let row = row.unwrap_or_else(|| {
            let row: Arc<str> = Arc::from(id);
            self.filings.push((Arc::clone(&row), true));
            row
        });
        self.rows
            .entry(row)
            .and_modify(|edit| edit.hold = Some(hold))
            .or_insert(Edit {
                hold: Some(hold),
                pass,
                output,
            });
        Ok(hold)
    }

    /// Whether the row `id` is a local edit, `output` when the run returned it.
    fn edited(
        &mut self,
        store: &EmbeddedStore,
        id: &str,
        output: bool,
    ) -> Result<bool, StorageError> {
        Ok(self.held(store, id, output)? != Hold::Free)
    }

    /// How the device holds the rows `docs` names: an edit if any is, else applied at the newest
    /// commit of the applied writes holding any (docs/spec/queries/watches.yaml, `OwnWrites`), and
    /// whether any read is archived.
    pub(super) fn read(
        &mut self,
        store: &EmbeddedStore,
        docs: &Docs,
    ) -> Result<(Hold, bool), StorageError> {
        let (mut held, mut archived) = (Hold::Free, false);
        'reads: for ids in docs.values() {
            for id in ids {
                match self.held(store, id, false)? {
                    Hold::Edit => {
                        held = Hold::Edit;
                        break 'reads;
                    }
                    Hold::Applied(at) => held = held.newest(at),
                    Hold::Archived => archived = true,
                    Hold::Free => {}
                }
            }
        }
        Ok((held, archived))
    }

    /// Whether the run returned the row `id`.
    fn output(&self, id: &str) -> bool {
        self.rows
            .get(id)
            .is_some_and(|edit| edit.pass == self.pass && edit.output)
    }

    /// Whether any document `value` carries, at any depth, is a local edit; each is noted as
    /// returned.
    fn returned(&mut self, store: &EmbeddedStore, value: &Value) -> Result<bool, StorageError> {
        Ok(match value {
            Value::Array(items) => {
                let mut any = false;
                for item in items {
                    any |= self.returned(store, item)?;
                }
                any
            }
            Value::Object(fields) => {
                let mut any = match fields.get("_id") {
                    Some(Value::String(id)) => self.edited(store, id, true)?,
                    _ => false,
                };
                for (_, field) in fields.iter() {
                    any |= self.returned(store, field)?;
                }
                any
            }
            _ => false,
        })
    }

    /// Whether every row the run returned that `outside` holds is a local edit.
    fn every_returned(&self, outside: impl Fn(&str) -> bool) -> bool {
        self.rows.iter().all(|(id, edit)| {
            edit.pass != self.pass || !edit.output || !outside(id) || edit.hold != Some(Hold::Free)
        })
    }

    /// Drops every row the run neither returned nor asked of.
    pub(super) fn forget(&mut self) {
        let pass = self.pass;
        let filings = &mut self.filings;
        self.rows.retain(|id, edit| {
            let keep = edit.pass == pass;
            if !keep {
                filings.push((Arc::clone(id), false));
            }
            keep
        });
    }
}

pub(super) struct Retained<'a> {
    entry: &'a ResultEntry,
    store: &'a EmbeddedStore,
    reading: &'a Readback,
    /// The mapping each hosted id outside the result's rows resolved to, read once per read-back.
    locals: BTreeMap<(String, String), Option<Local>>,
    /// docs/spec/storage/ids.md, Unnamed
    pub(super) unnamed: Vec<Arc<str>>,
    pub(super) copied: Copied,
}

impl<'a> Retained<'a> {
    pub(super) fn new(
        entry: &'a ResultEntry,
        store: &'a EmbeddedStore,
        reading: &'a Readback,
    ) -> Self {
        Self {
            entry,
            store,
            reading,
            locals: BTreeMap::new(),
            unnamed: Vec::new(),
            copied: Copied::default(),
        }
    }

    fn local(&mut self, table: &str, convex_id: &str) -> Result<Option<Local>, StorageError> {
        if let Some(held) = self.reading.local(self.entry, table, convex_id) {
            return Ok(held.clone());
        }
        let key = (table.to_owned(), convex_id.to_owned());
        if let Some(held) = self.locals.get(&key) {
            return Ok(held.clone());
        }
        let local = mapped(self.store, table, convex_id)?;
        self.locals.insert(key, local.clone());
        Ok(local)
    }

    /// The hosted result with every row and id it references translated to the device's, and
    /// every collaborative value it names read at the seq it names, as what is written over its
    /// skeleton: `None` while the store holds one of those fields at another seq.
    pub(super) fn reconstruct<'s>(
        &mut self,
        returns: Option<&Walk>,
        run: Option<&'s Value>,
    ) -> Result<Option<Spliced<'s>>, StorageError>
    where
        'a: 's,
    {
        let entry: &'a ResultEntry = self.entry;
        let mut by_read: BTreeMap<(&str, &[String]), Vec<String>> = BTreeMap::new();
        let mut occurrences: BTreeMap<(&str, &[String], String), usize> = BTreeMap::new();
        let mut locals = Vec::with_capacity(entry.rows.len());
        for row in &entry.rows {
            let Some(local) = self.local(&row.table, &row.row_id)? else {
                return Err(invariant(&format!(
                    "retained result references unmapped row {}/{}: storage invariant",
                    row.table, row.row_id
                )));
            };
            let read = (row.table.as_str(), row.keys.as_slice());
            let count = occurrences
                .entry((read.0, read.1, local.id.to_string()))
                .or_default();
            if *count == 0 {
                by_read.entry(read).or_default().push(local.id.to_string());
            }
            *count += 1;
            locals.push(local);
        }
        let mut documents: BTreeMap<(&str, &[String], String), Object> = BTreeMap::new();
        for ((table, keys), ids) in &by_read {
            let def = self.store.table(table)?;
            for id in ids {
                self.copied.row(
                    table,
                    id,
                    def.merge_fields
                        .iter()
                        .map(|field| field.field.as_str())
                        .filter(|field| keys.is_empty() || keys.iter().any(|key| key == field)),
                );
            }
            let read = self.store.doc().returned(table, ids, keys)?;
            self.unnamed.extend(read.unnamed.into_iter().map(Arc::from));
            let page = read.page;
            let names = self.store.doc().names(page.shape)?;
            for document in rows::documents(&names, &page).map_err(|refusal| {
                StorageError::Invariant(format!("a page of {table}: {refusal}"))
            })? {
                if let Some(id) = document.get("_id").and_then(Value::as_str) {
                    documents.insert((table, keys, id.to_owned()), document);
                }
            }
        }
        let mut spliced = Spliced::new(&entry.skeleton);
        for (row, local) in entry.rows.iter().zip(locals) {
            if local.deleted {
                if let Some((parent, place)) = element(&entry.skeleton, &row.path) {
                    spliced.gone.entry(parent).or_default().insert(place);
                    continue;
                }
                // docs/spec/queries/watches.yaml, Overlay
                let Some(splice) = run.and_then(|run| placed(run, &row.path)) else {
                    return Ok(None);
                };
                spliced.splices.insert(&row.path, splice);
                continue;
            }
            let at = (
                row.table.as_str(),
                row.keys.as_slice(),
                local.id.to_string(),
            );
            let last = occurrences.get_mut(&at).is_none_or(|count| {
                *count -= 1;
                *count == 0
            });
            let found = if last {
                documents.remove(&at)
            } else {
                documents.get(&at).cloned()
            };
            let local = at.2;
            let document = match found {
                Some(document) => Value::Object(document),
                None => self
                    .store
                    .remote()
                    .doc()
                    .base(&row.table, &local)?
                    .ok_or_else(|| {
                        invariant(&format!(
                            "retained result references absent non-dirty-deleted row {}/{local}: storage invariant",
                            row.table
                        ))
                    })?,
            };
            let document = projected(document, &row.keys);
            let document = match entry.skeleton.pointer(&row.path) {
                Some(Value::Object(_)) => Splice::merged(document),
                _ => Splice::Value(document),
            };
            spliced.splices.insert(&row.path, document);
        }
        let walks: Vec<&Walk> = returns.into_iter().collect();
        let mut pointer = String::new();
        self.localize(&mut spliced, &entry.skeleton, (&walks, None), &mut pointer)?;
        Ok(Some(spliced))
    }

    /// Each hosted id is localized through the one table that names it: the `v.id` its validator
    /// path declares (`walks`, the shapes at `pointer`), else the table its table number names. A
    /// row this device inserted under the id it minted is named by that id; every other id is the
    /// one its row is filed under. A row spliced in is localized in place; a string of the
    /// skeleton, `value` at `pointer` under the field `name`, is written as the id it binds to.
    fn localize(
        &mut self,
        spliced: &mut Spliced<'_>,
        value: &Value,
        (walks, name): (&[&Walk], Option<&str>),
        pointer: &mut String,
    ) -> Result<(), StorageError> {
        if let Some(splice) = spliced.splices.get_mut(pointer.as_str()) {
            let (Splice::Value(value) | Splice::Merged(value)) = splice else {
                return Ok(());
            };
            for walk in walks {
                walk.rewrite(value, &mut |tables, id| self.typed(tables, id))?;
            }
            self.localize_ids(value)?;
            if !matches!(splice, Splice::Merged(_)) {
                return Ok(());
            }
        }
        match value {
            Value::String(id) => {
                let mut bound: Option<String> = None;
                for walk in walks.iter().filter(|walk| !walk.tables().is_empty()) {
                    let at = bound.as_deref().unwrap_or(id);
                    if let Some(next) = self.typed(walk.tables(), at)? {
                        bound = Some(next);
                    }
                }
                if name == Some("_id")
                    && let Some(next) = self.bound(bound.as_deref().unwrap_or(id), None)?
                {
                    bound = Some(next);
                }
                if let Some(bound) = bound.filter(|bound| bound != id) {
                    spliced.bound.insert(pointer.clone(), bound);
                }
            }
            Value::Array(items) => {
                let mut inner = Vec::new();
                for walk in walks {
                    walk.inside(None, &mut inner);
                }
                for (at, item) in items.iter().enumerate() {
                    if spliced.removed(pointer, at) {
                        continue;
                    }
                    let end = pointer.len();
                    indexed(pointer, at);
                    self.localize(spliced, item, (&inner, None), pointer)?;
                    pointer.truncate(end);
                }
            }
            Value::Object(fields) => {
                for (key, field) in fields.iter() {
                    let mut inner = Vec::new();
                    for walk in walks {
                        walk.inside(Some(key), &mut inner);
                    }
                    let end = pointer.len();
                    keyed(pointer, key);
                    self.localize(spliced, field, (&inner, Some(key)), pointer)?;
                    pointer.truncate(end);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The local id hosted `id` at a position typed as one of `tables` is written as.
    fn typed(&mut self, tables: &[String], id: &str) -> Result<Option<String>, StorageError> {
        let typed = {
            let mut replicated = tables.iter().filter(|table| replicated(self.store, table));
            match (replicated.next(), replicated.next()) {
                (Some(table), None) => Some(table.as_str()),
                _ => None,
            }
        };
        self.bound(id, typed)
    }

    /// Every `_id` a returned object carries that the returns validator did not type.
    fn localize_ids(&mut self, value: &mut Value) -> Result<(), StorageError> {
        match value {
            Value::Array(items) => {
                for item in items {
                    self.localize_ids(item)?;
                }
            }
            Value::Object(fields) => {
                if let Some(Value::String(id)) = fields.get("_id")
                    && let Some(bound) = self.bound(&id.clone(), None)?
                {
                    fields.insert("_id", Value::String(bound));
                }
                for (_, field) in fields.iter_mut() {
                    self.localize_ids(field)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The local id hosted `id` is written as: `None` for an id the device files its row under.
    fn bound(&mut self, id: &str, typed: Option<&str>) -> Result<Option<String>, StorageError> {
        let Some(row @ value::RowId::Hosted { .. }) = value::RowId::decode(id) else {
            return Ok(None);
        };
        let table = match typed {
            Some(table) => table.to_owned(),
            None => match self.store.id().owner(row)? {
                Some(table) => table,
                None => return Ok(None),
            },
        };
        Ok(self
            .local(&table, id)?
            .map(|local| local.id.to_string())
            .filter(|local| local != id))
    }
}

/// The local row the hosted `convex_id` of `table` maps to.
fn mapped(
    store: &EmbeddedStore,
    table: &str,
    convex_id: &str,
) -> Result<Option<Local>, StorageError> {
    let Some(id) = value::RowId::decode(convex_id) else {
        return Ok(None);
    };
    Ok(store
        .id()
        .mapping(table, id)?
        .and_then(|mapping| match mapping.mapping {
            IdMappingContent::Mapped { .. } => Some(Local {
                id: Arc::from(mapping.local_id),
                deleted: false,
            }),
            IdMappingContent::Deleted { .. } => Some(Local {
                id: Arc::from(mapping.local_id),
                deleted: true,
            }),
            IdMappingContent::Local => None,
        }))
}

fn replicated(store: &EmbeddedStore, table: &str) -> bool {
    store
        .table(table)
        .is_ok_and(|def| def.placement == TablePlacement::Replicated)
}

/// How the device holds the row `id` against the deployment's copy of it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    Free,
    /// An applied write committed at this deployment time holds it until its row is released
    /// (docs/spec/sync/pages.yaml, Applied).
    Applied(i64),
    /// docs/spec/mutations/revisions.yaml, Listed
    Archived,
    Edit,
}

impl Hold {
    /// Applied at the newer of this hold's commit and `at`.
    const fn newest(self, at: i64) -> Self {
        match self {
            Self::Applied(newest) if newest >= at => self,
            _ => Self::Applied(at),
        }
    }
}

/// Whether the row `id` is a local edit worth showing over a retained result
/// (docs/spec/queries/watches.yaml, Overlay). Each is a probe of the row's keys, never of its
/// value.
fn hold(store: &EmbeddedStore, id: &str) -> Result<Hold, StorageError> {
    // A list item's or tree node's `_id` names no table, and so no row.
    let Some(row) = value::RowId::decode(id) else {
        return Ok(Hold::Free);
    };
    let Some(table) = store.id().owner(row)? else {
        return Ok(Hold::Free);
    };
    let table = table.as_str();
    // A row of the device's own tables is one the deployment never received, and no mapping
    // names it.
    if !replicated(store, table) {
        return Ok(Hold::Edit);
    }
    // A hosted id no mapping names is a row the device does not hold, which it never wrote.
    match store.id().resolve(table, row)? {
        Locus::Unbound { .. } if !matches!(row, value::RowId::Minted { .. }) => Ok(Hold::Free),
        filing @ (Locus::Unbound { .. } | Locus::Minted { hosted: None, .. }) => {
            Ok(if store.id().pending(table, &filing)? {
                Hold::Edit
            } else {
                Hold::Archived
            })
        }
        filing => {
            if store.remote().doc().changed(table, filing.id())? {
                return Ok(Hold::Edit);
            }
            let applied = match filing.hosted() {
                Some(hosted) => store.remote().settled().at(table, &hosted)?,
                None => None,
            };
            Ok(applied.map_or(Hold::Free, Hold::Applied))
        }
    }
}

/// Whether `value` holds an object with an `_id` at a pointer none of the result's rows sits at.
fn uncovered(value: &Value, pointer: &mut String, covered: &BTreeSet<&str>) -> bool {
    match value {
        Value::Array(items) => items.iter().enumerate().any(|(index, item)| {
            let at = pointer.len();
            pointer.push('/');
            pointer.push_str(&index.to_string());
            let found = uncovered(item, pointer, covered);
            pointer.truncate(at);
            found
        }),
        Value::Object(fields) => {
            if matches!(fields.get("_id"), Some(Value::String(_))) {
                return !covered.contains(pointer.as_str());
            }
            fields.iter().any(|(key, field)| {
                let at = pointer.len();
                pointer.push('/');
                pointer.push_str(&key.replace('~', "~0").replace('/', "~1"));
                let found = uncovered(field, pointer, covered);
                pointer.truncate(at);
                found
            })
        }
        _ => false,
    }
}

fn element<'a>(root: &Value, pointer: &'a str) -> Option<(&'a str, usize)> {
    let (parent, last) = pointer.rsplit_once('/')?;
    matches!(root.pointer(parent), Some(Value::Array(_)))
        .then(|| Some((parent, last.parse().ok()?)))?
}

/// What the run writes at `pointer`: its value there, or no field where it has none; `None` past
/// anything but an object: a list's places are the copy's alone.
fn placed(run: &Value, pointer: &str) -> Option<Splice> {
    let Some((_, path)) = pointer.split_once('/') else {
        return Some(Splice::Value(run.clone()));
    };
    let mut at = Some(run);
    for key in path.split('/') {
        let Some(Value::Object(fields)) = at else {
            return None;
        };
        at = fields.get(&key.replace("~1", "/").replace("~0", "~"));
    }
    Some(at.cloned().map_or(Splice::Absent, Splice::Value))
}

/// `at` as an RFC 6901 pointer's next token, written without a string of its own.
fn indexed(pointer: &mut String, at: usize) {
    pointer.push('/');
    let start = pointer.len();
    let mut rest = at;
    loop {
        let digit = u32::try_from(rest % 10).unwrap_or_default();
        pointer.insert(start, char::from_digit(digit, 10).unwrap_or('0'));
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
}

/// `name` as an RFC 6901 pointer's next token.
fn keyed(pointer: &mut String, name: &str) {
    pointer.push('/');
    if name.contains(['~', '/']) {
        pointer.push_str(&name.replace('~', "~0").replace('/', "~1"));
    } else {
        pointer.push_str(name);
    }
}

/// What a place of a retained result's skeleton is written as.
enum Splice {
    Value(Value),
    /// docs/spec/sync/pages.yaml, Projected
    Merged(Value),
    /// docs/spec/queries/watches.yaml, Overlay: an object's field the run does not return. An
    /// array's item stays the skeleton's.
    Absent,
}

impl Splice {
    fn merged(row: Value) -> Self {
        #[cfg(feature = "counters")]
        crate::MERGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self::Merged(row)
    }
}

/// A retained result read back as its skeleton and what is written over it: each row at its
/// place, the items of rows the device deleted taken out, each id the skeleton spells as the
/// device's, and the root fields the answer's end names. The answer is written once, at its
/// size, straight from the skeleton and the rows, never first a copy of either.
pub(super) struct Spliced<'s> {
    skeleton: &'s Value,
    /// docs/spec/sync/pages.yaml, Projected
    splices: BTreeMap<&'s str, Splice>,
    /// The items taken out, by the pointer of their array.
    gone: BTreeMap<&'s str, BTreeSet<usize>>,
    /// The device's id each string of the skeleton is written as, by its pointer.
    bound: BTreeMap<String, String>,
    ends: BTreeMap<&'static str, Value>,
}

/// A retained result's answer as its encoding, and what its pins read of it.
pub(super) struct Cache {
    pub(super) bytes: Vec<u8>,
    /// `isDone` is `false`.
    pub(super) open: bool,
    /// Its `page` is an array of no items.
    pub(super) empty: bool,
    pub(super) continued: Option<String>,
}

impl<'s> Spliced<'s> {
    fn new(skeleton: &'s Value) -> Self {
        Self {
            skeleton,
            splices: BTreeMap::new(),
            gone: BTreeMap::new(),
            bound: BTreeMap::new(),
            ends: BTreeMap::new(),
        }
    }

    fn removed(&self, pointer: &str, at: usize) -> bool {
        self.gone
            .get(pointer)
            .is_some_and(|gone| gone.contains(&at))
    }

    /// Whether the root is a row or the run's value, which nothing is written over.
    fn whole(&self) -> bool {
        matches!(
            self.splices.get(""),
            Some(Splice::Value(_) | Splice::Absent)
        )
    }

    fn root(&self) -> Option<&Value> {
        match self.splices.get("") {
            Some(Splice::Value(value)) => Some(value),
            Some(Splice::Absent) => None,
            Some(Splice::Merged(_)) | None => Some(self.skeleton),
        }
    }

    /// The root field `name` as the answer writes it.
    pub(super) fn field(&self, name: &str) -> Option<&Value> {
        if let Some(value) = self.ends.get(name) {
            return Some(value);
        }
        let held = match self.splices.get("") {
            Some(Splice::Merged(row)) => row.get(name),
            _ => None,
        };
        let Some(value) = self.root()?.as_object()?.get(name) else {
            return held;
        };
        if self.whole() {
            return Some(value);
        }
        let mut pointer = String::new();
        keyed(&mut pointer, name);
        match self.splices.get(pointer.as_str()) {
            Some(Splice::Value(value)) => Some(value),
            Some(Splice::Absent) => held,
            Some(Splice::Merged(_)) | None => Some(value),
        }
    }

    /// Writes the root field `name` as `value`.
    pub(super) fn set(&mut self, name: &'static str, value: Value) {
        self.ends.insert(name, value);
    }

    /// The items of the root's `page` the answer writes, by their places.
    fn items(&self) -> Option<impl DoubleEndedIterator<Item = usize>> {
        let count = self.field("page")?.as_array()?.len();
        let whole = self.whole();
        Some((0..count).filter(move |at| whole || !self.removed("/page", *at)))
    }

    /// The last item of the root's `page` as the answer writes it.
    pub(super) fn last(&self) -> Option<Cow<'_, Value>> {
        let at = self.items()?.next_back()?;
        let item = self.field("page")?.as_array()?.get(at)?;
        if self.whole() {
            return Some(Cow::Borrowed(item));
        }
        let mut pointer = String::from("/page");
        indexed(&mut pointer, at);
        let merged = match self.splices.get(pointer.as_str()) {
            Some(Splice::Value(value)) => return Some(Cow::Borrowed(value)),
            Some(Splice::Merged(Value::Object(row))) => Some(row),
            _ => None,
        };
        let start = pointer.len();
        let bound: Vec<(&str, &str)> = self
            .bound
            .range::<str, _>((Bound::Included(pointer.as_str()), Bound::Unbounded))
            .take_while(|(at, _)| {
                at.starts_with(pointer.as_str())
                    && at
                        .get(start..)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .map(|(at, id)| (at.get(start..).unwrap_or_default(), id.as_str()))
            .collect();
        if bound.is_empty() && merged.is_none() {
            return Some(Cow::Borrowed(item));
        }
        let mut item = item.clone();
        if let (Some(row), Value::Object(fields)) = (merged, &mut item) {
            for (name, value) in row.iter() {
                if fields.get(name).is_none() {
                    fields.insert(name, value.clone());
                }
            }
        }
        for (at, id) in bound {
            if let Some(slot) = item.pointer_mut(at) {
                *slot = Value::String(id.to_owned());
            }
        }
        Some(Cow::Owned(item))
    }

    /// The answer's encoding, written once at its size.
    pub(super) fn cache(&self) -> Cache {
        let mut size = Writer::measure();
        self.place(&mut size, self.skeleton, &mut String::new());
        let mut out = Writer::with_capacity(size.size());
        self.place(&mut out, self.skeleton, &mut String::new());
        Cache {
            bytes: out.finish(),
            open: self.field("isDone") == Some(&Value::Boolean(false)),
            empty: self.items().is_some_and(|mut items| items.next().is_none()),
            continued: self
                .field("continueCursor")
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }

    /// Writes the place at `pointer`, where the skeleton holds `value`.
    fn place(&self, out: &mut Writer, value: &Value, pointer: &mut String) {
        match (self.splices.get(pointer.as_str()), value) {
            (Some(Splice::Value(spliced)), _) => {
                match spliced {
                    Value::Object(fields) if pointer.is_empty() => self.object(out, fields, None),
                    _ => spliced.write(out),
                }
                return;
            }
            (Some(Splice::Merged(Value::Object(row))), Value::Object(fields)) => {
                self.merged(out, row, fields, pointer);
                return;
            }
            _ => {}
        }
        match value {
            Value::String(_) => match self.bound.get(pointer.as_str()) {
                Some(bound) => text(out, bound),
                None => value.write(out),
            },
            Value::Array(items) => {
                let gone = self.gone.get(pointer.as_str());
                let kept = |at: &usize| gone.is_none_or(|gone| !gone.contains(at));
                out.byte(Tag::ARRAY);
                out.count((0..items.len()).filter(kept).count());
                for (at, item) in items.iter().enumerate().filter(|(at, _)| kept(at)) {
                    let end = pointer.len();
                    indexed(pointer, at);
                    self.place(out, item, pointer);
                    pointer.truncate(end);
                }
            }
            Value::Object(fields) => self.object(out, fields, Some(pointer)),
            _ => value.write(out),
        }
    }

    /// Writes `fields`, at `pointer` in the skeleton or else spliced in whole, with the end's
    /// fields over the root's.
    fn object(&self, out: &mut Writer, fields: &Object, mut pointer: Option<&mut String>) {
        let root = pointer.as_deref().is_none_or(String::is_empty);
        let ends = root.then_some(&self.ends);
        let mut count = ends.map_or_default(BTreeMap::len);
        for (name, _) in fields.iter() {
            if !ends.is_some_and(|ends| ends.contains_key(name))
                && !self.absent(pointer.as_deref_mut(), name)
            {
                count += 1;
            }
        }
        out.byte(Tag::OBJECT);
        out.count(count);
        let mut ends = ends.into_iter().flatten().peekable();
        for (name, field) in fields.iter() {
            while let Some((end, value)) = ends.next_if(|(end, _)| **end < name) {
                out.str(end);
                value.write(out);
            }
            if let Some((end, value)) = ends.next_if(|(end, _)| **end == name) {
                out.str(end);
                value.write(out);
                continue;
            }
            let Some(pointer) = pointer.as_deref_mut() else {
                out.str(name);
                field.write(out);
                continue;
            };
            let end = pointer.len();
            keyed(pointer, name);
            if !matches!(self.splices.get(pointer.as_str()), Some(Splice::Absent)) {
                out.str(name);
                self.place(out, field, pointer);
            }
            pointer.truncate(end);
        }
        for (end, value) in ends {
            out.str(end);
            value.write(out);
        }
    }

    /// docs/spec/sync/pages.yaml, Projected
    fn merged(&self, out: &mut Writer, row: &Object, fields: &Object, pointer: &mut String) {
        let ends = pointer.is_empty().then_some(&self.ends);
        let names: BTreeSet<&str> = row
            .iter()
            .chain(fields.iter())
            .map(|(name, _)| name)
            .chain(ends.into_iter().flat_map(|ends| ends.keys().copied()))
            .collect();
        let mut shown = Vec::with_capacity(names.len());
        for name in names {
            let end = ends.and_then(|ends| ends.get(name));
            let field = fields
                .get(name)
                .filter(|_| end.is_none() && !self.absent(Some(pointer), name));
            let held = end.or_else(|| row.get(name)).filter(|_| field.is_none());
            if held.is_some() || field.is_some() {
                shown.push((name, held, field));
            }
        }
        out.byte(Tag::OBJECT);
        out.count(shown.len());
        for (name, held, field) in shown {
            out.str(name);
            match (held, field) {
                (Some(value), _) => value.write(out),
                (None, Some(field)) => {
                    let end = pointer.len();
                    keyed(pointer, name);
                    self.place(out, field, pointer);
                    pointer.truncate(end);
                }
                (None, None) => {}
            }
        }
    }

    fn absent(&self, pointer: Option<&mut String>, name: &str) -> bool {
        let Some(pointer) = pointer else {
            return false;
        };
        let end = pointer.len();
        keyed(pointer, name);
        let absent = matches!(self.splices.get(pointer.as_str()), Some(Splice::Absent));
        pointer.truncate(end);
        absent
    }
}

/// `text` as [`Value::String`] encodes it.
fn text(out: &mut Writer, text: &str) {
    if let Some(id) = value::Minted::decode(text) {
        id.write(out);
    } else {
        out.byte(Tag::STRING);
        out.str(text);
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invariant(message: &str) -> StorageError {
    StorageError::Invariant(message.to_owned())
}

/// docs/spec/sync/pages.yaml, Projected
fn projected(document: Value, keys: &[String]) -> Value {
    let Value::Object(mut fields) = document else {
        return document;
    };
    if keys.is_empty() {
        return Value::Object(fields);
    }
    let mut projected = Object::default();
    for key in keys {
        if let Some(value) = fields.remove(key) {
            projected.insert(key.as_str(), value);
        }
    }
    Value::Object(projected)
}
