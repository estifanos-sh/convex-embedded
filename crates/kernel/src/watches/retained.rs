//! One retained hosted result read back over the store (docs/laws/pages.md): whether it answers a
//! watch over the run's own value, and the value it answers, each row and id it names translated
//! to the device's and each collaborative value read at the seq it names.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::walk::Walk;
use storage::{EmbeddedStore, IdMappingContent, ResultEntry, RowKey, StorageError, TablePlacement};
use value::{Object, Value};

use crate::handlers::ids::owner;
use crate::handlers::rows;

/// The local row a hosted id names, and whether the device deleted it.
#[derive(Clone)]
struct Local {
    id: String,
    deleted: bool,
}

/// Why a retained result cannot be read back over the store.
pub(super) enum Unread {
    /// It carries an id no disclosure names: the run's own value answers.
    Unattributable,
    Store(StorageError),
}

impl From<StorageError> for Unread {
    fn from(error: StorageError) -> Self {
        Self::Store(error)
    }
}

/// Whether the result answers over the run's value, and whether every id it names is one of its
/// rows (`covered`).
pub(super) struct Standing {
    pub(super) retained: bool,
    pub(super) covered: bool,
}

/// What reading one retained result back keeps while the store holds it at one digest: whether
/// its rows cover its skeleton, and the local row each of its rows maps to, read once and again
/// only for a row a write of this device reached since.
pub(super) struct Reading {
    covered: bool,
    /// Each row's mapping, by hosted table and id.
    locals: BTreeMap<(String, String), Option<Local>>,
    /// The hosted row each mapped local id is, by which a write since reaches it.
    hosted: BTreeMap<String, (String, String)>,
    /// The local ids the rows map to, those of them the device deleted, and the rows no mapping
    /// names.
    members: BTreeSet<String>,
    deleted: BTreeSet<String>,
    unmapped: usize,
    /// The table of each row the page holds, by hosted id.
    tables: BTreeMap<String, String>,
}

impl Reading {
    pub(super) fn new(entry: &ResultEntry, store: &EmbeddedStore) -> Result<Self, StorageError> {
        let mut reading = Self {
            covered: false,
            locals: BTreeMap::new(),
            hosted: BTreeMap::new(),
            members: BTreeSet::new(),
            deleted: BTreeSet::new(),
            unmapped: 0,
            tables: entry
                .members
                .iter()
                .map(|member| (member.server_document_id.clone(), member.table.clone()))
                .collect(),
        };
        for row in &entry.rows {
            let key = (row.table.clone(), row.row_id.clone());
            if reading.locals.contains_key(&key) {
                continue;
            }
            let local = mapped(store, &row.table, &row.row_id)?;
            reading.file(&key, local.as_ref(), true);
            reading.locals.insert(key, local);
        }
        let paths: BTreeSet<&str> = entry.rows.iter().map(|row| row.path.as_str()).collect();
        reading.covered = !uncovered(&entry.skeleton, &mut String::new(), &paths);
        Ok(reading)
    }

    /// Counts `local` as the mapping of the row `key`, or stops counting it (`held` false).
    fn file(&mut self, key: &(String, String), local: Option<&Local>, held: bool) {
        let Some(local) = local else {
            self.unmapped = if held {
                self.unmapped + 1
            } else {
                self.unmapped.saturating_sub(1)
            };
            return;
        };
        if held {
            self.hosted.insert(local.id.clone(), key.clone());
            self.members.insert(local.id.clone());
            if local.deleted {
                self.deleted.insert(local.id.clone());
            }
        } else {
            self.hosted.remove(&local.id);
            self.members.remove(&local.id);
            self.deleted.remove(&local.id);
        }
    }

    /// Reads again the mapping of each row among `moved`, the rows the device wrote since.
    pub(super) fn touch(
        &mut self,
        store: &EmbeddedStore,
        moved: &[RowKey],
    ) -> Result<(), StorageError> {
        for row in moved {
            let Some(key) = self.hosted.get(&row.document_id).cloned() else {
                continue;
            };
            let local = mapped(store, &key.0, &key.1)?;
            let held = self.locals.insert(key.clone(), local.clone()).flatten();
            self.file(&key, held.as_ref(), false);
            self.file(&key, local.as_ref(), true);
        }
        Ok(())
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
                && edits.every_returned(|id| !self.members.contains(id))
        } else {
            !self.deleted.is_empty() || returned
        };
        edits.forget();
        let foreign = foreign || misses.iter().any(|id| !self.deleted.contains(id));
        Ok(Standing {
            retained: foreign || !agrees,
            covered: !self.members.is_empty() && self.covered,
        })
    }

    /// Whether every row of the result the run did not return is a local edit.
    fn every_kept(&self, store: &EmbeddedStore, edits: &mut Edits) -> Result<bool, StorageError> {
        for id in &self.members {
            if !edits.output(id) && !edits.edited(store, id, false)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether each row a watch's runs returned is a local edit ([`edited`]), kept between its runs:
/// a row is asked of the store once, then again only once a write of this device reaches it, or
/// while it is an edit, so a rerun that returns R rows of which Δ were written asks of those Δ
/// and the edits standing, never of all R.
#[derive(Default)]
pub(super) struct Edits {
    /// The partition the answers were read in, and the last commit whose writes they saw.
    partition: Option<String>,
    since: Option<i64>,
    /// By local id: what the store answered, and whether the current run returned it.
    rows: BTreeMap<String, Edit>,
    pass: u32,
    replicated: BTreeMap<String, bool>,
}

#[derive(Clone, Copy)]
struct Edit {
    edited: bool,
    pass: u32,
    output: bool,
}

impl Edits {
    /// Starts a run's reading in `partition`: forgets what a write since reached, and answers
    /// those rows.
    pub(super) fn refresh(
        &mut self,
        store: &EmbeddedStore,
        partition: &str,
    ) -> Result<Vec<RowKey>, StorageError> {
        if self.partition.as_deref() != Some(partition) {
            self.partition = Some(partition.to_owned());
            self.since = None;
            self.rows.clear();
        }
        let (since, moved) = store.remote().doc().dirtied(self.since)?;
        self.since = Some(since);
        for row in &moved {
            self.rows.remove(&row.document_id);
        }
        self.pass = self.pass.wrapping_add(1);
        Ok(moved)
    }

    /// Whether the row `id` is a local edit, `output` when the run returned it.
    fn edited(
        &mut self,
        store: &EmbeddedStore,
        id: &str,
        output: bool,
    ) -> Result<bool, StorageError> {
        let pass = self.pass;
        let known = self.rows.get_mut(id).map(|edit| {
            if edit.pass != pass {
                edit.pass = pass;
                edit.output = false;
            }
            edit.output |= output;
            edit.edited
        });
        if known == Some(false) {
            return Ok(false);
        }
        let edited = edited(store, &mut self.replicated, id)?;
        match self.rows.get_mut(id) {
            Some(edit) => edit.edited = edited,
            None => {
                self.rows.insert(
                    id.to_owned(),
                    Edit {
                        edited,
                        pass,
                        output,
                    },
                );
            }
        }
        Ok(edited)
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
        self.rows
            .iter()
            .all(|(id, edit)| edit.pass != self.pass || !edit.output || !outside(id) || edit.edited)
    }

    /// Drops every row the run neither returned nor asked of.
    fn forget(&mut self) {
        let pass = self.pass;
        self.rows.retain(|_, edit| edit.pass == pass);
    }
}

pub(super) struct Retained<'a> {
    entry: &'a ResultEntry,
    store: &'a EmbeddedStore,
    reading: &'a Reading,
    /// The mapping each hosted id outside the result's rows resolved to, read once per read-back.
    locals: BTreeMap<(String, String), Option<Local>>,
}

impl<'a> Retained<'a> {
    pub(super) const fn new(
        entry: &'a ResultEntry,
        store: &'a EmbeddedStore,
        reading: &'a Reading,
    ) -> Self {
        Self {
            entry,
            store,
            reading,
            locals: BTreeMap::new(),
        }
    }

    fn local(&mut self, table: &str, convex_id: &str) -> Result<Option<Local>, StorageError> {
        let key = (table.to_owned(), convex_id.to_owned());
        if let Some(held) = self
            .reading
            .locals
            .get(&key)
            .or_else(|| self.locals.get(&key))
        {
            return Ok(held.clone());
        }
        let local = mapped(self.store, table, convex_id)?;
        self.locals.insert(key, local.clone());
        Ok(local)
    }

    /// The hosted result with every row and id it references translated to the device's, and
    /// every collaborative value it names read at the seq it names: `None` while the store holds
    /// one of those fields at another seq.
    pub(super) fn reconstruct(&mut self, returns: Option<&Walk>) -> Result<Option<Value>, Unread> {
        let mut root = self.entry.skeleton.clone();
        let mut by_table: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut locals = Vec::with_capacity(self.entry.rows.len());
        for row in &self.entry.rows {
            let Some(local) = self.local(&row.table, &row.row_id)? else {
                return Err(invariant(&format!(
                    "retained result references unmapped row {}/{}: storage invariant",
                    row.table, row.row_id
                ))
                .into());
            };
            by_table
                .entry(row.table.as_str())
                .or_default()
                .push(local.id.clone());
            locals.push(local.id);
        }
        let mut documents: BTreeMap<(&str, String), Object> = BTreeMap::new();
        for (table, ids) in &by_table {
            let page = self.store.doc().read(table, ids, None, false)?;
            let names = self.store.doc().names(page.shape)?;
            for document in rows::documents(&names, &page).map_err(|refusal| {
                StorageError::Invariant(format!("a page of {table}: {refusal}"))
            })? {
                if let Some(id) = document.get("_id").and_then(Value::as_str) {
                    documents.insert((table, id.to_owned()), document);
                }
            }
        }
        for (row, local) in self.entry.rows.iter().zip(locals) {
            let document = match documents.remove(&(row.table.as_str(), local.clone())) {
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
            put(&mut root, &row.path, Some(document));
        }
        for field in &self.entry.fields {
            let Some(local) = self.local(&field.table, &field.row_id)? else {
                return Ok(None);
            };
            let Some(value) =
                self.store
                    .fields()
                    .canonical(&field.table, &local.id, &field.field, field.seq)?
            else {
                return Ok(None);
            };
            put(&mut root, &field.path, value.pointer(&field.at).cloned());
        }
        self.localize(&mut root, returns)?;
        Ok(Some(root))
    }

    /// Each hosted id is localized through the one table that names it: the `v.id` its validator
    /// path declares, else the table of the page member it is. An id neither names is one no
    /// disclosure attributes, so no mapping is probed for it.
    fn localize(&mut self, root: &mut Value, returns: Option<&Walk>) -> Result<(), Unread> {
        let mut replicated: BTreeMap<String, bool> = BTreeMap::new();
        let mut unattributable = false;
        let mut failed = None;
        if let Some(walk) = returns {
            let mut bind = |tables: &[String], id: &str| -> Result<Option<String>, StorageError> {
                let typed: Vec<&String> = tables
                    .iter()
                    .filter(|table| is_replicated(self.store, &mut replicated, table))
                    .collect();
                let typed = match typed.as_slice() {
                    [table] => Some((*table).clone()),
                    _ => None,
                };
                match self.bound(id, typed.as_deref(), &mut replicated) {
                    Ok(bound) => Ok(bound),
                    Err(Unread::Unattributable) => {
                        unattributable = true;
                        Err(StorageError::Invariant(String::new()))
                    }
                    Err(Unread::Store(error)) => {
                        failed = Some(error);
                        Err(StorageError::Invariant(String::new()))
                    }
                }
            };
            let rewritten = walk.rewrite(root, &mut bind);
            if unattributable {
                return Err(Unread::Unattributable);
            }
            if let Some(error) = failed {
                return Err(error.into());
            }
            rewritten?;
        }
        self.localize_ids(root, &mut replicated)
    }

    /// Every `_id` a returned object carries that the returns validator did not type.
    fn localize_ids(
        &mut self,
        value: &mut Value,
        replicated: &mut BTreeMap<String, bool>,
    ) -> Result<(), Unread> {
        match value {
            Value::Array(items) => {
                for item in items {
                    self.localize_ids(item, replicated)?;
                }
            }
            Value::Object(fields) => {
                if let Some(Value::String(id)) = fields.get("_id") {
                    if let Some(bound) = self.bound(&id.clone(), None, replicated)? {
                        fields.insert("_id", Value::String(bound));
                    }
                }
                for (_, field) in fields.iter_mut() {
                    self.localize_ids(field, replicated)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The local id hosted `id` is written as: `None` for an id already the device's.
    fn bound(
        &mut self,
        id: &str,
        typed: Option<&str>,
        replicated: &mut BTreeMap<String, bool>,
    ) -> Result<Option<String>, Unread> {
        if owner(id).is_some() {
            return Ok(None);
        }
        let member = self.reading.tables.get(id).map(String::as_str);
        let table =
            typed.or_else(|| member.filter(|member| is_replicated(self.store, replicated, member)));
        let Some(table) = table else {
            return Err(match member {
                None => Unread::Unattributable,
                Some(member) => invariant(&format!(
                    "retained result references unmapped id {member}/{id}: storage invariant"
                ))
                .into(),
            });
        };
        let table = table.to_owned();
        match self.local(&table, id)? {
            Some(local) => Ok(Some(local.id)),
            None => Err(match member {
                None => Unread::Unattributable,
                Some(member) => invariant(&format!(
                    "retained result references unmapped id {member}/{id}: storage invariant"
                ))
                .into(),
            }),
        }
    }
}

/// The local row the hosted `convex_id` of `table` maps to.
fn mapped(
    store: &EmbeddedStore,
    table: &str,
    convex_id: &str,
) -> Result<Option<Local>, StorageError> {
    Ok(store
        .id()
        .hosted()
        .read(table, convex_id)?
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

fn is_replicated(store: &EmbeddedStore, held: &mut BTreeMap<String, bool>, table: &str) -> bool {
    *held.entry(table.to_owned()).or_insert_with(|| {
        store
            .table(table)
            .is_ok_and(|def| def.placement == TablePlacement::Replicated)
    })
}

/// Whether the row `id` is a local edit worth showing over a retained result: one the store never
/// received from the deployment, or one a write of this device still pending changed, whatever
/// value it left, as Convex invalidates a read on any write to the document it read
/// (docs/laws/pages.md). Each is a probe of the row's keys, never of its value.
fn edited(
    store: &EmbeddedStore,
    replicated: &mut BTreeMap<String, bool>,
    id: &str,
) -> Result<bool, StorageError> {
    // A list item's or tree node's `_id` names no table, and so no row.
    let Some(table) = owner(id) else {
        return Ok(false);
    };
    // A row of the device's own tables is one the deployment never received, and no mapping
    // names it.
    if !is_replicated(store, replicated, table) {
        return Ok(true);
    }
    match store.id().read(table, id)? {
        None => Ok(true),
        Some(mapping) if mapping.mapping == IdMappingContent::Local => Ok(true),
        Some(_) => store.remote().doc().changed(table, id),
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
