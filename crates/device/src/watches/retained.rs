//! One retained hosted result read back over the store (docs/laws/pages.md): whether it answers a
//! watch over the run's own value, and the value it answers, each row and id it names translated
//! to the device's and each collaborative value read at the seq it names.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::walk::Walk;
use storage::{EmbeddedStore, IdMappingContent, ResultEntry, StorageError, TablePlacement};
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

pub(super) struct Retained<'a> {
    entry: &'a ResultEntry,
    store: &'a EmbeddedStore,
    members: BTreeMap<&'a str, &'a str>,
    /// The mapping each hosted id resolved to, read once per result.
    locals: BTreeMap<(String, String), Option<Local>>,
}

impl<'a> Retained<'a> {
    pub(super) fn new(entry: &'a ResultEntry, store: &'a EmbeddedStore) -> Self {
        let members = entry
            .members
            .iter()
            .map(|member| (member.server_document_id.as_str(), member.table.as_str()))
            .collect();
        Self {
            entry,
            store,
            members,
            locals: BTreeMap::new(),
        }
    }

    fn local(&mut self, table: &str, convex_id: &str) -> Result<Option<Local>, StorageError> {
        let key = (table.to_owned(), convex_id.to_owned());
        if let Some(held) = self.locals.get(&key) {
            return Ok(held.clone());
        }
        let local = self
            .store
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
            });
        self.locals.insert(key, local.clone());
        Ok(local)
    }

    /// Whether this result answers over the run that read with `foreign` and `misses` and returned
    /// the documents `outputs`: a read the local store could not answer defers to it; otherwise
    /// the run's value stands when a covered result agrees with it row for row, or when an
    /// uncovered one shows no local edit worth keeping.
    pub(super) fn stands(
        &mut self,
        foreign: bool,
        misses: &[String],
        outputs: &BTreeSet<String>,
    ) -> Result<Standing, StorageError> {
        let mut members = BTreeSet::new();
        let mut deleted = BTreeSet::new();
        let mut unmapped = 0usize;
        for row in &self.entry.rows {
            match self.local(&row.table, &row.row_id)? {
                None => unmapped += 1,
                Some(local) => {
                    if local.deleted {
                        deleted.insert(local.id.clone());
                    }
                    members.insert(local.id);
                }
            }
        }
        let paths: BTreeSet<&str> = self
            .entry
            .rows
            .iter()
            .map(|row| row.path.as_str())
            .collect();
        let covered = !uncovered(&self.entry.skeleton, &mut String::new(), &paths);
        let mut optimistic = Optimistic::new(self.store);
        let agrees = if covered {
            unmapped == 0
                && every(
                    members.iter().filter(|id| !outputs.contains(*id)),
                    &mut optimistic,
                )?
                && every(
                    outputs.iter().filter(|id| !members.contains(*id)),
                    &mut optimistic,
                )?
        } else {
            !deleted.is_empty() || any(outputs.iter(), &mut optimistic)?
        };
        let foreign = foreign || misses.iter().any(|id| !deleted.contains(id));
        Ok(Standing {
            retained: foreign || !agrees,
            covered: !members.is_empty() && covered,
        })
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
        let member = self.members.get(id).copied();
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

fn is_replicated(store: &EmbeddedStore, held: &mut BTreeMap<String, bool>, table: &str) -> bool {
    *held.entry(table.to_owned()).or_insert_with(|| {
        store
            .table(table)
            .is_ok_and(|def| def.placement == TablePlacement::Replicated)
    })
}

fn every<'i>(
    ids: impl Iterator<Item = &'i String>,
    optimistic: &mut Optimistic<'_>,
) -> Result<bool, StorageError> {
    for id in ids {
        if !optimistic.edited(id)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn any<'i>(
    ids: impl Iterator<Item = &'i String>,
    optimistic: &mut Optimistic<'_>,
) -> Result<bool, StorageError> {
    for id in ids {
        if optimistic.edited(id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A row the store never received from the deployment, or changed since, is a local edit worth
/// showing over a retained result.
struct Optimistic<'a> {
    store: &'a EmbeddedStore,
    merged: BTreeMap<String, Paths>,
}

impl<'a> Optimistic<'a> {
    fn new(store: &'a EmbeddedStore) -> Self {
        Self {
            store,
            merged: BTreeMap::new(),
        }
    }

    fn edited(&mut self, id: &str) -> Result<bool, StorageError> {
        // A list item's or tree node's `_id` names no table, and so no row.
        let Some(table) = owner(id) else {
            return Ok(false);
        };
        let store = self.store;
        match store.id().read(table, id)? {
            None => return Ok(true),
            Some(mapping) if mapping.mapping == IdMappingContent::Local => return Ok(true),
            Some(_) => {}
        }
        let Some(base) = store.remote().doc().base(table, id)? else {
            return Ok(true);
        };
        // The comparison omits every collaborative field, so none is built.
        let page = store
            .doc()
            .read(table, &[id.to_owned()], Some(&[]), false)?;
        let names = store.doc().names(page.shape)?;
        let Some(current) = rows::documents(&names, &page)
            .map_err(|refusal| StorageError::Invariant(format!("a page of {table}: {refusal}")))?
            .into_iter()
            .next()
        else {
            return Ok(true);
        };
        let Value::Object(base) = base else {
            return Ok(true);
        };
        if !self.merged.contains_key(table) {
            let paths = Paths::compile(store.table(table).ok().as_deref());
            self.merged.insert(table.to_owned(), paths);
        }
        let omitted = self.merged.get(table);
        Ok(!plain_equal(&current, &base, omitted, true))
    }
}

/// A table's collaborative fields as a tree of their dotted paths.
#[derive(Default)]
struct Paths {
    field: bool,
    children: BTreeMap<String, Paths>,
}

impl Paths {
    fn compile(def: Option<&storage::TableDef>) -> Self {
        let mut root = Self::default();
        for merged in def.map_or(&[][..], |def| &def.merge_fields) {
            let mut at = &mut root;
            for segment in merged.field.split('.') {
                at = at.children.entry(segment.to_owned()).or_default();
            }
            at.field = true;
        }
        root
    }
}

/// Whether two rows hold the same values, leaving out the `omitted` paths and, at the top, the
/// system fields.
fn plain_equal(left: &Object, right: &Object, omitted: Option<&Paths>, top: bool) -> bool {
    let keys: BTreeSet<&str> = left.keys().chain(right.keys()).collect();
    for key in keys {
        if top && (key == "_id" || key == "_creationTime") {
            continue;
        }
        let below = omitted.and_then(|paths| paths.children.get(key));
        if below.is_some_and(|below| below.field) {
            continue;
        }
        let (a, b) = (left.get(key), right.get(key));
        if let (Some(below), Some(Value::Object(a)), Some(Value::Object(b))) = (below, a, b) {
            if !plain_equal(a, b, Some(below), false) {
                return false;
            }
            continue;
        }
        if a != b {
            return false;
        }
    }
    true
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

/// Every document `_id` a value carries, at any depth.
pub(super) fn outputs(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                outputs(item, out);
            }
        }
        Value::Object(fields) => {
            if let Some(Value::String(id)) = fields.get("_id") {
                out.insert(id.clone());
            }
            for (_, field) in fields.iter() {
                outputs(field, out);
            }
        }
        _ => {}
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
