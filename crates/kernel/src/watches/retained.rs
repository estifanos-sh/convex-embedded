//! docs/spec/queries/watches.yaml, Overlay

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use storage::walk::Walk;
use storage::{IdMappingContent, Locus, ResultEntry, RowKey, StorageError, TablePlacement};
use value::{Object, Tag, Value, Writer};

use crate::handlers::rows;
use crate::handlers::tracker::{Copied, Ids, Owned};

use super::readers::Reader;
use super::records::Records;

/// docs/spec/runtime/dispatch.yaml, Readback
#[derive(Clone)]
struct Local {
    id: Arc<str>,
    deleted: bool,
    /// docs/spec/runtime/dispatch.yaml, Readback
    hosted: Option<Box<str>>,
}

impl Local {
    /// docs/spec/runtime/dispatch.yaml, Readback
    fn hosted(&self) -> &str {
        self.hosted.as_deref().unwrap_or(&self.id)
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn of(local_id: String, deleted: bool, convex_id: &str) -> Self {
        Self {
            hosted: (local_id != convex_id).then(|| Box::from(convex_id)),
            id: Arc::from(local_id),
            deleted,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readback
pub(super) struct Coverage {
    pub(super) stands: Stands,
    pub(super) covered: bool,
    pub(super) own: bool,
}

/// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/queries/watches.yaml, Holds
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stands {
    Run,
    Copy,
    Held,
}

/// docs/spec/runtime/dispatch.yaml, Readback
pub(super) struct Readback {
    covered: bool,
    /// docs/spec/queries/pagination.yaml, Short
    open: bool,
    /// docs/spec/runtime/dispatch.yaml, Readback
    locals: Vec<Option<Local>>,
    places: Vec<u32>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    hosted: Vec<u32>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    deleted: BTreeSet<String>,
    unmapped: usize,
    /// docs/spec/runtime/dispatch.yaml, Readback
    fresh: bool,
}

/// docs/engineering/size.yaml, Generics
type Order<'a> = &'a mut dyn FnMut(&u32, &u32) -> std::cmp::Ordering;

fn named(entry: &ResultEntry, place: u32) -> (&str, &str) {
    entry
        .rows
        .get(place as usize)
        .map_or(("", ""), |row| (row.table.as_str(), row.row_id.as_str()))
}

impl Readback {
    pub(super) fn new(
        entry: &ResultEntry,
        store: &storage::Step<'_>,
    ) -> Result<Self, StorageError> {
        let count = u32::try_from(entry.rows.len())
            .map_err(|_| invariant("a retained result holds more rows than a place names"))?;
        let mut places: Vec<u32> = (0..count).collect();
        let order: Order<'_> = &mut |left, right| {
            named(entry, *left)
                .cmp(&named(entry, *right))
                .then(left.cmp(right))
        };
        places.sort_by(order);
        places.dedup_by(|later, first| named(entry, *later) == named(entry, *first));
        let mut reading = Self {
            covered: false,
            open: entry.skeleton.get("isDone") == Some(&Value::Boolean(false)),
            locals: vec![None; entry.rows.len()],
            places,
            hosted: Vec::new(),
            deleted: BTreeSet::new(),
            unmapped: 0,
            fresh: true,
        };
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
        let order: Order<'_> = &mut |left, right| self.id(*left).cmp(&self.id(*right));
        hosted.sort_by(order);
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

    /// docs/spec/runtime/dispatch.yaml, Readback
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

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(super) fn touch(
        &mut self,
        store: &storage::Step<'_>,
        moved: &[RowKey],
    ) -> Result<(), StorageError> {
        let mut reached = Vec::new();
        for row in moved {
            reached.extend(
                self.mapping(&row.document_id)
                    .iter()
                    .map(|place| (row.table.as_str(), *place)),
            );
        }
        let mut renamed = false;
        for (table, place) in &reached {
            let Some(Some(held)) = self.locals.get(*place as usize) else {
                continue;
            };
            let local = mapped(store, table, held.hosted())?.map(|local| {
                if held.id == local.id {
                    Local {
                        id: Arc::clone(&held.id),
                        ..local
                    }
                } else {
                    local
                }
            });
            let held = self
                .locals
                .get_mut(*place as usize)
                .and_then(|held| std::mem::replace(held, local.clone()));
            renamed |= held.as_ref().map(|held| &held.id) != local.as_ref().map(|local| &local.id);
            self.file(held.as_ref(), false);
            self.file(local.as_ref(), true);
        }
        if renamed {
            self.index();
            self.fresh = true;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(super) fn heard(&mut self, records: &Records) -> Option<Vec<Arc<str>>> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        for local in self.locals.iter_mut().flatten() {
            records.intern(&mut local.id);
        }
        let mut ids: Vec<Arc<str>> = Vec::with_capacity(self.hosted.len());
        for local in self
            .hosted
            .iter()
            .filter_map(|place| self.locals.get(*place as usize)?.as_ref())
        {
            if ids.last() != Some(&local.id) {
                ids.push(Arc::clone(&local.id));
            }
        }
        Some(ids)
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(super) fn owned(
        &self,
        store: &storage::Step<'_>,
        edits: &mut Heard<'_>,
        read: &Ids,
        entry: &ResultEntry,
    ) -> Result<Owned, StorageError> {
        let locals = self
            .locals
            .iter()
            .map(|local| local.as_ref().map(|local| &local.id));
        let copied = (entry.rows.iter().map(|row| &row.table)).zip(locals);
        let read = (read.iter()).flat_map(|(table, ids)| ids.iter().map(move |id| (table, id)));
        let mut owned = Owned::new();
        for (table, id) in read.chain(copied.filter_map(|(table, id)| Some((table, id?)))) {
            if edits.held(store, (id, Some(id)), false)? != Hold::Free {
                owned.push((table.clone(), Arc::clone(id)));
            }
        }
        Ok(owned)
    }

    /// docs/spec/queries/pagination.yaml, Short
    pub(super) const fn open(&self) -> bool {
        self.open
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn moved(&self) -> bool {
        !self.deleted.is_empty()
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(super) fn stands(
        &self,
        store: &storage::Step<'_>,
        edits: &mut Heard<'_>,
        (foreign, misses): (bool, &[String]),
        answer: &[u8],
    ) -> Result<Coverage, StorageError> {
        let returned = edits.returned(store, &mut value::Reader::new(answer))?;
        let agrees = if self.covered {
            self.unmapped == 0
                && !self.any_heard(store, edits, false)?
                && edits.every_returned(|id| !self.holds(id))
        } else {
            !self.deleted.is_empty() || returned
        };
        let foreign = foreign || misses.iter().any(|id| !self.deleted.contains(id));
        let stands = if !foreign && agrees {
            Stands::Run
        } else if self.any_heard(store, edits, true)? {
            Stands::Held
        } else {
            Stands::Copy
        };
        edits.forget();
        Ok(Coverage {
            stands,
            covered: !self.hosted.is_empty() && self.covered,
            own: returned,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/queries/watches.yaml, Holds
    fn any_heard(
        &self,
        store: &storage::Step<'_>,
        edits: &mut Heard<'_>,
        edited: bool,
    ) -> Result<bool, StorageError> {
        for id in self.hosted.iter().filter_map(|place| self.id(*place)) {
            if (edited || !edits.output(id)) && edits.edited(store, id, false)? == edited {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// docs/spec/runtime/dispatch.yaml, Readback, Readers
#[derive(Default)]
pub(super) struct Edits {
    /// docs/spec/runtime/dispatch.yaml, Readback
    partition: Option<String>,
    /// docs/spec/runtime/dispatch.yaml, Readback, Readers
    rows: Vec<(u32, Edit)>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    fresh: FxHashMap<u32, Edit>,
    pass: u32,
}

#[derive(Clone, Copy)]
struct Edit {
    hold: Option<Hold>,
    pass: u32,
    output: bool,
}

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Unreturned
pub(super) struct Heard<'a> {
    edits: &'a mut Edits,
    records: &'a mut Records,
    watch: Reader,
    quiet: Quiet,
}

/// docs/spec/runtime/dispatch.yaml, Readback
#[derive(Default)]
struct Quiet(Vec<(String, bool)>);

impl Quiet {
    fn over(&mut self, store: &storage::Step<'_>, table: &str) -> Result<bool, StorageError> {
        if let Some((_, quiet)) = self.0.iter().find(|(asked, _)| asked == table) {
            return Ok(*quiet);
        }
        let quiet = store.remote().doc().quiet(table)?;
        self.0.push((table.to_owned(), quiet));
        Ok(quiet)
    }
}

impl Edits {
    pub(super) fn hearing<'a>(&'a mut self, records: &'a mut Records, watch: Reader) -> Heard<'a> {
        Heard {
            edits: self,
            records,
            watch,
            quiet: Quiet::default(),
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn heard(&self) -> impl Iterator<Item = u32> + use<'_> {
        self.rows().map(|(number, _)| number)
    }

    /// docs/spec/queries/watches.yaml, Kept; docs/spec/mutations/revisions.yaml, Own
    pub(super) fn archived(&self) -> bool {
        self.rows()
            .any(|(_, edit)| edit.hold == Some(Hold::Archived))
    }

    fn rows(&self) -> impl Iterator<Item = (u32, &Edit)> {
        self.rows
            .iter()
            .map(|(number, edit)| (*number, edit))
            .chain(self.fresh.iter().map(|(number, edit)| (*number, edit)))
    }

    fn get(&self, number: u32) -> Option<&Edit> {
        match self.rows.binary_search_by_key(&number, |(held, _)| *held) {
            Ok(at) => self.rows.get(at).map(|(_, edit)| edit),
            Err(_) => self.fresh.get(&number),
        }
    }

    fn get_mut(&mut self, number: u32) -> Option<&mut Edit> {
        match self.rows.binary_search_by_key(&number, |(held, _)| *held) {
            Ok(at) => self.rows.get_mut(at).map(|(_, edit)| edit),
            Err(_) => self.fresh.get_mut(&number),
        }
    }
}

impl Heard<'_> {
    /// docs/spec/queries/watches.yaml, Holds, Throws
    pub(super) fn holds_edit(&mut self, store: &storage::Step<'_>) -> Result<bool, StorageError> {
        let heard: Vec<String> = (self.edits.heard())
            .filter_map(|number| self.records.id(number).map(str::to_owned))
            .collect();
        let mut held = false;
        for id in heard {
            held |= self.held(store, (&id, None), false)? == Hold::Edit;
        }
        Ok(held)
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(super) fn refresh(&mut self, partition: &str, moved: &[RowKey]) {
        let Self {
            edits,
            records,
            watch,
            quiet,
        } = self;
        *quiet = Quiet::default();
        if edits.partition.as_deref() != Some(partition) {
            edits.partition = Some(partition.to_owned());
            for (number, _) in std::mem::take(&mut edits.rows)
                .into_iter()
                .chain(std::mem::take(&mut edits.fresh))
            {
                records.unhear(number, *watch);
            }
        }
        for row in moved {
            if let Some(edit) = records
                .number(&row.document_id)
                .and_then(|number| edits.get_mut(number))
            {
                edit.hold = None;
            }
        }
        edits.pass = edits.pass.wrapping_add(1);
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn held(
        &mut self,
        store: &storage::Step<'_>,
        (id, shared): (&str, Option<&Arc<str>>),
        output: bool,
    ) -> Result<Hold, StorageError> {
        let pass = self.edits.pass;
        let known = self.records.number(id).and_then(|number| {
            let edit = self.edits.get_mut(number)?;
            if edit.pass != pass {
                edit.pass = pass;
                edit.output = false;
            }
            edit.output |= output;
            Some((number, edit.hold))
        });
        if let Some((_, Some(Hold::Free))) = known {
            return Ok(Hold::Free);
        }
        let hold = hold(store, id, &mut self.quiet)?;
        let number = match known {
            Some((number, _)) => number,
            None => self.records.hear(id, shared, self.watch),
        };
        if let Some(edit) = self.edits.get_mut(number) {
            edit.hold = Some(hold);
        } else {
            self.edits.fresh.insert(
                number,
                Edit {
                    hold: Some(hold),
                    pass,
                    output,
                },
            );
        }
        Ok(hold)
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn edited(
        &mut self,
        store: &storage::Step<'_>,
        id: &str,
        output: bool,
    ) -> Result<bool, StorageError> {
        Ok(self.held(store, (id, None), output)? != Hold::Free)
    }

    /// docs/spec/queries/watches.yaml, `OwnWrites`; docs/spec/mutations/revisions.yaml, Listed
    pub(super) fn read(
        &mut self,
        store: &storage::Step<'_>,
        docs: &Ids,
        online: bool,
    ) -> Result<(Hold, bool), StorageError> {
        let (mut held, mut archived) = (Hold::Free, false);
        'reads: for ids in docs.values() {
            for id in ids {
                match self.held(store, (id, Some(id)), false)? {
                    Hold::Edit => held = Hold::Edit,
                    Hold::Applied(at) | Hold::Rendered(Some(at)) if held != Hold::Edit => {
                        held = held.newest(at);
                    }
                    Hold::Archived => archived = true,
                    Hold::Applied(_) | Hold::Rendered(_) | Hold::Free => {}
                }
                // docs/spec/mutations/revisions.yaml, Listed
                if held == Hold::Edit && (archived || !online) {
                    break 'reads;
                }
            }
        }
        Ok((held, archived))
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn output(&self, id: &str) -> bool {
        self.records
            .number(id)
            .and_then(|number| self.edits.get(number))
            .is_some_and(|edit| edit.pass == self.edits.pass && edit.output)
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn returned(
        &mut self,
        store: &storage::Step<'_>,
        input: &mut value::Reader<'_>,
    ) -> Result<bool, StorageError> {
        let unvalued =
            |_| StorageError::Invariant("a query returned bytes that are not a value".to_owned());
        let tag = input.clone().byte().map_err(unvalued)?;
        if !matches!(tag, Tag::ARRAY | Tag::OBJECT) {
            Value::skip(input).map_err(unvalued)?;
            return Ok(false);
        }
        input.byte().map_err(unvalued)?;
        let mut any = false;
        for _ in 0..input.count().map_err(unvalued)? {
            if tag == Tag::OBJECT && input.text().map_err(unvalued)? == "_id" {
                let field = Value::span(&mut input.clone()).map_err(unvalued)?;
                if let Some(id) = Value::spelled(field).map_err(unvalued)?
                    && value::RowId::decode(&id).is_some()
                {
                    any |= self.edited(store, &id, true)?;
                }
            }
            any |= self.returned(store, input)?;
        }
        Ok(any)
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    fn every_returned(&self, outside: impl Fn(&str) -> bool) -> bool {
        let pass = self.edits.pass;
        self.edits.rows().all(|(number, edit)| {
            edit.pass != pass
                || !edit.output
                || edit.hold != Some(Hold::Free)
                || !self.records.id(number).is_some_and(&outside)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Readback
    pub(super) fn forget(&mut self) {
        let Self {
            edits,
            records,
            watch,
            quiet: _,
        } = self;
        let pass = edits.pass;
        let mut keep = |(number, edit): &(u32, Edit)| {
            let keep = edit.pass == pass;
            if !keep {
                records.unhear(*number, *watch);
            }
            keep
        };
        edits.rows.retain(&mut keep);
        let mut fresh: Vec<(u32, Edit)> = std::mem::take(&mut edits.fresh)
            .into_iter()
            .filter(&mut keep)
            .collect();
        if fresh.is_empty() {
            edits.rows.shrink_to_fit();
            return;
        }
        fresh.sort_unstable_by_key(|(number, _)| *number);
        let held = std::mem::take(&mut edits.rows);
        let mut rows = Vec::with_capacity(held.len() + fresh.len());
        let (mut held, mut fresh) = (held.into_iter().peekable(), fresh.into_iter().peekable());
        while let Some(next) = match (held.peek(), fresh.peek()) {
            (Some(left), Some(right)) if left.0 < right.0 => held.next(),
            (Some(_), Some(_)) | (None, _) => fresh.next(),
            (Some(_), None) => held.next(),
        } {
            rows.push(next);
        }
        edits.rows = rows;
    }
}

/// docs/spec/runtime/dispatch.yaml, Localized
type Rows<'r> = BTreeMap<(&'r str, &'r [String], String), Object>;

pub(super) struct Retained<'a> {
    entry: &'a ResultEntry,
    store: &'a storage::Step<'a>,
    reading: &'a Readback,
    /// docs/spec/queries/watches.yaml, Unreturned
    sent: bool,
    /// docs/spec/runtime/dispatch.yaml, Readback
    locals: BTreeMap<(String, String), Option<Local>>,
    /// docs/spec/storage/ids.md, Unnamed
    pub(super) unnamed: Vec<Arc<str>>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) paired: Vec<Arc<str>>,
    pub(super) copied: Copied,
}

impl<'a> Retained<'a> {
    pub(super) fn new(
        entry: &'a ResultEntry,
        store: &'a storage::Step<'a>,
        reading: &'a Readback,
        sent: bool,
    ) -> Self {
        Self {
            entry,
            store,
            reading,
            sent,
            locals: BTreeMap::new(),
            unnamed: Vec::new(),
            paired: Vec::new(),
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

    /// docs/spec/runtime/dispatch.yaml, Localized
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
        let mut documents = self.documents(&by_read)?;
        let mut spliced = Spliced::new(&entry.skeleton);
        for (row, local) in entry.rows.iter().zip(locals) {
            if local.deleted && !self.sent {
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
            let deleted = local.deleted;
            let local = at.2;
            let document = match found {
                Some(document) => Value::Object(document),
                // docs/spec/queries/watches.yaml, Unreturned
                None if deleted => return Ok(None),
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
                Some(Value::Object(_)) => Splice::Merged(document),
                _ => Splice::Value(document),
            };
            spliced.splices.insert(&row.path, document);
        }
        let walks: Vec<&Walk> = returns.into_iter().collect();
        let mut pointer = String::new();
        #[cfg(feature = "counters")]
        let _localizing = storage::Phase::enter("retained localize");
        self.localize(&mut spliced, &entry.skeleton, &walks, &mut pointer)?;
        Ok(Some(spliced))
    }

    /// docs/spec/runtime/dispatch.yaml, Localized; docs/spec/queries/watches.yaml, Unreturned
    fn documents<'r>(
        &mut self,
        by_read: &BTreeMap<(&'r str, &'r [String]), Vec<String>>,
    ) -> Result<Rows<'r>, StorageError> {
        let mut documents = BTreeMap::new();
        for (&(table, keys), ids) in by_read {
            let def = self.store.embedded().table(table)?;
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
            if self.sent {
                for (id, row) in self.store.remote().doc().answered(table, ids)? {
                    if let Value::Object(row) = row {
                        documents.insert((table, keys, id), row);
                    }
                }
            }
        }
        Ok(documents)
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn localize(
        &mut self,
        spliced: &mut Spliced<'_>,
        value: &Value,
        walks: &[&Walk],
        pointer: &mut String,
    ) -> Result<(), StorageError> {
        if let Some(splice) = spliced.splices.get_mut(pointer.as_str()) {
            let (Splice::Value(value) | Splice::Merged(value)) = splice else {
                return Ok(());
            };
            self.rebind(value, walks)?;
            if !matches!(splice, Splice::Merged(_)) {
                return Ok(());
            }
        }
        match value {
            Value::String(id) => {
                if let Some(bound) = self.bind(walks, id)? {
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
                    self.localize(spliced, item, &inner, pointer)?;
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
                    self.localize(spliced, field, &inner, pointer)?;
                    pointer.truncate(end);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn rebind(&mut self, value: &mut Value, walks: &[&Walk]) -> Result<(), StorageError> {
        match value {
            Value::String(id) => {
                if let Some(bound) = self.bind(walks, id)? {
                    *value = Value::String(bound);
                }
            }
            Value::Array(items) => {
                let mut inner = Vec::new();
                for walk in walks {
                    walk.inside(None, &mut inner);
                }
                for item in items {
                    self.rebind(item, &inner)?;
                }
            }
            Value::Object(fields) => {
                for (key, field) in fields.iter_mut() {
                    let mut inner = Vec::new();
                    for walk in walks {
                        walk.inside(Some(key), &mut inner);
                    }
                    self.rebind(field, &inner)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn bind(&mut self, walks: &[&Walk], id: &str) -> Result<Option<String>, StorageError> {
        let mut typed = walks
            .iter()
            .filter(|walk| !walk.tables().is_empty())
            .peekable();
        let bound = if typed.peek().is_none() {
            self.bound(id, None)?
        } else {
            let mut bound: Option<String> = None;
            for walk in typed {
                let at = bound.as_deref().unwrap_or(id);
                if let Some(next) = self.typed(walk.tables(), at)? {
                    bound = Some(next);
                }
            }
            bound
        };
        Ok(bound.filter(|bound| bound != id))
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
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

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn bound(&mut self, id: &str, typed: Option<&str>) -> Result<Option<String>, StorageError> {
        let Some(row @ value::RowId::Hosted { .. }) = value::RowId::decode(id) else {
            return Ok(None);
        };
        #[cfg(feature = "counters")]
        let _walked = storage::Phase::enter("retained id");
        let table = if let Some(table) = typed {
            table.to_owned()
        } else {
            let Some(table) = self.store.id().owner(row)? else {
                self.paired.push(Arc::from(id));
                return Ok(None);
            };
            table
        };
        let Some(local) = self.local(&table, id)? else {
            if replicated(self.store, &table) {
                self.paired.push(Arc::from(id));
            }
            return Ok(None);
        };
        Ok(Some(local.id.to_string()).filter(|local| local != id))
    }
}

/// docs/spec/runtime/dispatch.yaml, Localized
fn mapped(
    store: &storage::Step<'_>,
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
            IdMappingContent::Mapped { .. } | IdMappingContent::Placed { .. } => {
                Some(Local::of(mapping.local_id, false, convex_id))
            }
            IdMappingContent::Deleted { .. } => Some(Local::of(mapping.local_id, true, convex_id)),
            IdMappingContent::Local => None,
        }))
}

fn replicated(store: &storage::Step<'_>, table: &str) -> bool {
    store
        .embedded()
        .table(table)
        .is_ok_and(|def| def.placement == TablePlacement::Replicated)
}

/// docs/spec/runtime/dispatch.yaml, Readback
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    Free,
    /// docs/spec/sync/pages.yaml, Applied
    Applied(i64),
    /// docs/spec/mutations/revisions.yaml, Listed
    Archived,
    Edit,
    /// docs/spec/runtime/dispatch.yaml, Readback; docs/spec/sync/peers.yaml, Overlaid
    Rendered(Option<i64>),
}

impl Hold {
    /// docs/spec/runtime/dispatch.yaml, Readback
    const fn newest(self, at: i64) -> Self {
        match self {
            Self::Applied(newest) if newest >= at => self,
            _ => Self::Applied(at),
        }
    }
}

/// docs/spec/queries/watches.yaml, Rebuilt; docs/spec/mutations/revisions.yaml, Called, Own
pub(super) fn alone(
    store: &storage::Step<'_>,
    (table, walk): (&str, &str),
    first: Option<&storage::ColValue>,
) -> Result<bool, StorageError> {
    if !replicated(store, table) {
        return Ok(true);
    }
    let Some(storage::ColValue::Text(first)) = first else {
        return Ok(false);
    };
    // docs/spec/mutations/revisions.yaml, Own, Refused
    if table == storage::REVISIONS
        && (first == storage::CALLED
            || walk.starts_with("by_origin_") && matches!(first.as_str(), "unseen" | "rejected")
            || walk.starts_with("by_revid")
                && (first.starts_with("archive:") || first.starts_with("notice:")))
    {
        return Ok(true);
    }
    let Some(row) = value::RowId::decode(first) else {
        return Ok(false);
    };
    match store.id().owner(row)? {
        Some(table) => store.id().made(&table, first),
        None => Ok(false),
    }
}

/// docs/spec/queries/watches.yaml, Overlay
fn hold(store: &storage::Step<'_>, id: &str, quiet: &mut Quiet) -> Result<Hold, StorageError> {
    // docs/spec/runtime/dispatch.yaml, Readback
    let Some(row) = value::RowId::decode(id) else {
        return Ok(Hold::Free);
    };
    let Some(table) = store.id().owner(row)? else {
        return Ok(Hold::Free);
    };
    let table = table.as_str();
    // docs/spec/runtime/dispatch.yaml, Readback; docs/spec/files/upload.yaml, Bind
    if table == "_storage" {
        return Ok(match store.id().resolve(table, row)? {
            Locus::Minted { hosted: None, .. } => Hold::Edit,
            _ => Hold::Free,
        });
    }
    // docs/spec/runtime/dispatch.yaml, Readback
    if !replicated(store, table) {
        return Ok(Hold::Edit);
    }
    // docs/spec/runtime/dispatch.yaml, Readback
    if matches!(row, value::RowId::Hosted { .. }) && quiet.over(store, table)? {
        return Ok(Hold::Free);
    }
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
            let rendered = store.remote().doc().rendered(table, filing.id())?;
            let applied = match filing.hosted() {
                Some(hosted) => store.remote().settled().at(table, &hosted)?,
                None => None,
            };
            if rendered {
                return Ok(Hold::Rendered(applied));
            }
            Ok(applied.map_or(Hold::Free, Hold::Applied))
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readback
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

/// docs/spec/runtime/dispatch.yaml, Localized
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

/// docs/spec/runtime/dispatch.yaml, Localized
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

/// docs/spec/runtime/dispatch.yaml, Localized
fn keyed(pointer: &mut String, name: &str) {
    pointer.push('/');
    if name.contains(['~', '/']) {
        pointer.push_str(&name.replace('~', "~0").replace('/', "~1"));
    } else {
        pointer.push_str(name);
    }
}

/// docs/spec/runtime/dispatch.yaml, Localized
enum Splice {
    Value(Value),
    /// docs/spec/sync/pages.yaml, Projected
    Merged(Value),
    /// docs/spec/runtime/dispatch.yaml, Localized; docs/spec/queries/watches.yaml, Overlay
    Absent,
}

/// docs/spec/runtime/dispatch.yaml, Localized
pub(super) struct Spliced<'s> {
    skeleton: &'s Value,
    /// docs/spec/sync/pages.yaml, Projected
    splices: BTreeMap<&'s str, Splice>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    gone: BTreeMap<&'s str, BTreeSet<usize>>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    bound: BTreeMap<String, String>,
    /// docs/spec/fields/sealed.yaml, Served
    urls: BTreeMap<String, Option<String>>,
    ends: BTreeMap<&'static str, Value>,
}

/// docs/spec/runtime/dispatch.yaml, Localized
pub(super) struct Cache {
    pub(super) bytes: Vec<u8>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) open: bool,
    /// docs/spec/runtime/dispatch.yaml, Localized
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
            urls: BTreeMap::new(),
            ends: BTreeMap::new(),
        }
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub(super) fn localize(&mut self, urls: BTreeMap<String, Option<String>>) {
        self.urls = urls;
    }

    fn removed(&self, pointer: &str, at: usize) -> bool {
        self.gone
            .get(pointer)
            .is_some_and(|gone| gone.contains(&at))
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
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

    /// docs/spec/runtime/dispatch.yaml, Localized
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

    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) fn set(&mut self, name: &'static str, value: Value) {
        self.ends.insert(name, value);
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn items(&self) -> Option<impl DoubleEndedIterator<Item = usize>> {
        let count = self.field("page")?.as_array()?.len();
        let whole = self.whole();
        Some((0..count).filter(move |at| whole || !self.removed("/page", *at)))
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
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

    /// docs/spec/runtime/dispatch.yaml, Localized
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

    /// docs/spec/runtime/dispatch.yaml, Localized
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
            Value::String(held) => match (self.bound.get(pointer.as_str()), self.urls.get(held)) {
                (Some(bound), _) | (None, Some(Some(bound))) => text(out, bound),
                (None, Some(None)) => Value::Null.write(out),
                (None, None) => value.write(out),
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

    /// docs/spec/runtime/dispatch.yaml, Localized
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

/// docs/spec/runtime/dispatch.yaml, Localized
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
