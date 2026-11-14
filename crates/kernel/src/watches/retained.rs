//! One retained hosted result read back over the store (docs/spec/queries/watches.yaml, Overlay):
//! whether it answers a watch over the run's own value, and the value it answers, each row and id
//! it names translated to the device's.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use storage::walk::Walk;
use storage::{
    EmbeddedStore, Filing, IdMappingContent, ResultEntry, RowKey, StorageError, TablePlacement,
};
use value::{Object, Value};

use crate::handlers::rows;
use crate::handlers::tracker::{Copied, ReadDocs};

/// The local row a hosted id names, and whether the device deleted it.
#[derive(Clone)]
struct Local {
    id: String,
    deleted: bool,
}

/// Whether the result answers over the run's value, whether every id it names is one of its
/// rows (`covered`), and whether the run returned a row of this device's own write (`own`).
pub(super) struct Standing {
    pub(super) retained: bool,
    pub(super) covered: bool,
    pub(super) own: bool,
}

/// What reading one retained result back keeps while the store holds it at one digest: whether
/// its rows cover its skeleton, and the local row each of its rows maps to, read once and again
/// only for a row a write of this device reached since. Rows are named by their place among the
/// result's, never by a copy of their ids.
pub(super) struct Reading {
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

impl Reading {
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
            .map(|local| local.id.as_str())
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
            self.deleted.remove(&local.id);
        } else if local.deleted {
            self.deleted.insert(local.id.clone());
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
                .filter_map(|local| local.as_ref().map(|local| Arc::from(local.id.as_str())))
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
    ) -> Result<Standing, StorageError> {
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
        Ok(Standing {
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
/// and the edits standing, never of all R; the rows it starts or stops holding are filed with the
/// watches as they change, never as a copy of all R.
#[derive(Default)]
pub(super) struct Edits {
    /// The partition the answers were read in.
    partition: Option<String>,
    /// By local id: what the store answered, `None` once a write reaches the row, and whether the
    /// current run returned it.
    rows: FxHashMap<Arc<str>, Edit>,
    /// The rows of `rows` asked again though a run no longer reads them: a write of this device
    /// holds them or reached them since (docs/spec/queries/watches.yaml, `OwnWrites`).
    standing: FxHashSet<Arc<str>>,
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
    /// Starts a run's reading in `partition`, forgetting what the rows `moved` held.
    pub(super) fn refresh(&mut self, partition: &str, moved: &[RowKey]) {
        if self.partition.as_deref() != Some(partition) {
            self.partition = Some(partition.to_owned());
            self.standing.clear();
            self.filings
                .extend(self.rows.drain().map(|(id, _)| (id, false)));
        }
        for row in moved {
            if let Some(edit) = self.rows.get_mut(row.document_id.as_str()) {
                edit.hold = None;
            }
            if let Some((id, _)) = self.rows.get_key_value(row.document_id.as_str()) {
                self.standing.insert(Arc::clone(id));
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
            .entry(Arc::clone(&row))
            .and_modify(|edit| edit.hold = Some(hold))
            .or_insert(Edit {
                hold: Some(hold),
                pass,
                output,
            });
        if matches!(hold, Hold::Edit | Hold::Applied(_)) {
            self.standing.insert(row);
        } else {
            self.standing.remove(&row);
        }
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

    /// How the device holds the rows `docs` names and the rows its writes moved out of what the
    /// run read: an edit if any is, else applied at the newest commit of the applied writes
    /// holding any (docs/spec/queries/watches.yaml, `OwnWrites`), and whether any read is archived.
    pub(super) fn read(
        &mut self,
        store: &EmbeddedStore,
        docs: &[ReadDocs],
    ) -> Result<(Hold, bool), StorageError> {
        let (mut held, mut archived) = (Hold::Free, false);
        for read in docs {
            for id in &read.ids {
                match self.held(store, id, false)? {
                    Hold::Edit => return Ok((Hold::Edit, archived)),
                    Hold::Applied(at) => held = held.newest(at),
                    Hold::Archived => archived = true,
                    Hold::Free => {}
                }
            }
        }
        let pass = self.pass;
        let left: Vec<Arc<str>> = self
            .standing
            .iter()
            .filter(|id| self.rows.get(&***id).is_some_and(|edit| edit.pass != pass))
            .cloned()
            .collect();
        for id in left {
            match self.held(store, &id, false)? {
                Hold::Edit => return Ok((Hold::Edit, archived)),
                Hold::Applied(at) => held = held.newest(at),
                Hold::Archived | Hold::Free => {}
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

    /// Drops every row the run neither returned nor asked of, unless it stands.
    fn forget(&mut self) {
        let pass = self.pass;
        let (filings, standing) = (&mut self.filings, &self.standing);
        self.rows.retain(|id, edit| {
            let keep = edit.pass == pass || standing.contains(id);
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
    reading: &'a Reading,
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
        reading: &'a Reading,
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
    /// every collaborative value it names read at the seq it names: `None` while the store holds
    /// one of those fields at another seq.
    pub(super) fn reconstruct(
        &mut self,
        returns: Option<&Walk>,
        run: Option<&Value>,
    ) -> Result<Option<Value>, StorageError> {
        let mut root = self.entry.skeleton.clone();
        let mut by_read: BTreeMap<(&str, &[String]), Vec<String>> = BTreeMap::new();
        let mut occurrences: BTreeMap<(&str, &[String], String), usize> = BTreeMap::new();
        let mut locals = Vec::with_capacity(self.entry.rows.len());
        let mut gone: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        for row in &self.entry.rows {
            let Some(local) = self.local(&row.table, &row.row_id)? else {
                return Err(invariant(&format!(
                    "retained result references unmapped row {}/{}: storage invariant",
                    row.table, row.row_id
                )));
            };
            let read = (row.table.as_str(), row.keys.as_slice());
            let count = occurrences
                .entry((read.0, read.1, local.id.clone()))
                .or_default();
            if *count == 0 {
                by_read.entry(read).or_default().push(local.id.clone());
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
        for (row, local) in self.entry.rows.iter().zip(locals) {
            if local.deleted {
                if let Some((parent, place)) = element(&mut root, &row.path) {
                    gone.entry(parent).or_default().insert(place);
                    continue;
                }
                // docs/spec/queries/watches.yaml, Overlay
                if !run.is_some_and(|run| place(&mut root, run, &row.path)) {
                    return Ok(None);
                }
                continue;
            }
            let at = (row.table.as_str(), row.keys.as_slice(), local.id);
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
            put(&mut root, &row.path, Some(projected(document, &row.keys)));
        }
        for (parent, places) in gone.iter().rev() {
            if let Some(Value::Array(items)) = root.pointer_mut(parent) {
                let mut at = 0;
                items.retain(|_| {
                    at += 1;
                    !places.contains(&(at - 1))
                });
            }
        }
        self.localize(&mut root, returns)?;
        Ok(Some(root))
    }

    /// Each hosted id is localized through the one table that names it: the `v.id` its validator
    /// path declares, else the table its table number names. A row this device inserted under the
    /// id it minted is named by that id; every other id is the one its row is filed under.
    fn localize(&mut self, root: &mut Value, returns: Option<&Walk>) -> Result<(), StorageError> {
        if let Some(walk) = returns {
            let mut bind = |tables: &[String], id: &str| -> Result<Option<String>, StorageError> {
                let typed: Vec<&String> = tables
                    .iter()
                    .filter(|table| replicated(self.store, table))
                    .collect();
                let typed = match typed.as_slice() {
                    [table] => Some((*table).clone()),
                    _ => None,
                };
                self.bound(id, typed.as_deref())
            };
            walk.rewrite(root, &mut bind)?;
        }
        self.localize_ids(root)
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
                if let Some(Value::String(id)) = fields.get("_id") {
                    if let Some(bound) = self.bound(&id.clone(), None)? {
                        fields.insert("_id", Value::String(bound));
                    }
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
            .map(|local| local.id)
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
                id: mapping.local_id,
                deleted: false,
            }),
            IdMappingContent::Deleted { .. } => Some(Local {
                id: mapping.local_id,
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
        Filing::Unbound { .. } if !matches!(row, value::RowId::Minted { .. }) => Ok(Hold::Free),
        filing @ (Filing::Unbound { .. } | Filing::Minted { hosted: None, .. }) => {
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

fn element<'a>(root: &mut Value, pointer: &'a str) -> Option<(&'a str, usize)> {
    let (parent, last) = pointer.rsplit_once('/')?;
    matches!(root.pointer_mut(parent), Some(Value::Array(_)))
        .then(|| Some((parent, last.parse().ok()?)))?
}

/// False past anything but an object: a list's places are the copy's alone.
fn place(root: &mut Value, run: &Value, pointer: &str) -> bool {
    let Some((_, path)) = pointer.split_once('/') else {
        *root = run.clone();
        return true;
    };
    let mut at = Some(run);
    for key in path.split('/') {
        let Some(Value::Object(fields)) = at else {
            return false;
        };
        at = fields.get(&key.replace("~1", "/").replace("~0", "~"));
    }
    put(root, pointer, at.cloned());
    true
}

/// Writes `value` at the RFC 6901 `pointer` of `root`, or takes the key away for `None`.
fn put(root: &mut Value, pointer: &str, value: Option<Value>) {
    let Some((parent, last)) = pointer.rsplit_once('/') else {
        if let Some(value) = value {
            *root = value;
        }
        return;
    };
    let last = last.replace("~1", "/").replace("~0", "~");
    match root.pointer_mut(parent) {
        Some(Value::Object(fields)) => match value {
            Some(value) => {
                fields.insert(Arc::<str>::from(last.as_str()), value);
            }
            None => {
                fields.remove(&last);
            }
        },
        Some(Value::Array(items)) => {
            if let (Some(slot), Some(value)) = (
                last.parse::<usize>().ok().and_then(|at| items.get_mut(at)),
                value,
            ) {
                *slot = value;
            }
        }
        _ => {}
    }
}

#[cold]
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
