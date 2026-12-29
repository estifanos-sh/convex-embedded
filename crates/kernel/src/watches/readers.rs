//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::WatchChange;
use storage::ColValue;
use value::Value;

use crate::handlers::tracker::{Key, Match, ReadSet, ReadWindow, Valued, match_order};

use super::intervals::{Filed, Intervals};
use super::records::{Filers, Records, Role, Slot};

pub(crate) type Reader = u32;

struct Index {
    fields: Vec<String>,
    readers: Intervals,
}

type ByTable<T> = BTreeMap<String, T>;
type Set = BTreeSet<Reader>;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy)]
pub(super) enum Within<'a> {
    First,
    At(Reader, &'a Match),
    Last,
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    pub(super) slot: Slot,
    pub(super) at: Within<'a>,
}

/// docs/spec/runtime/dispatch.yaml, Readers
pub(super) trait Placed {
    fn place(&self) -> Place<'_>;
}

impl Placed for Place<'_> {
    fn place(&self) -> Place<'_> {
        *self
    }
}

impl Ord for dyn Placed + '_ {
    fn cmp(&self, other: &Self) -> Ordering {
        let (left, right) = (self.place(), other.place());
        left.slot
            .cmp(&right.slot)
            .then_with(|| match (left.at, right.at) {
                (Within::At(left, residual), Within::At(right, other)) => {
                    left.cmp(&right).then_with(|| match_order(residual, other))
                }
                (Within::First, Within::First) | (Within::Last, Within::Last) => Ordering::Equal,
                (Within::First, _) | (_, Within::Last) => Ordering::Less,
                (_, Within::First) | (Within::Last, _) => Ordering::Greater,
            })
    }
}

impl PartialOrd for dyn Placed + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for dyn Placed + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for dyn Placed + '_ {}

/// docs/spec/runtime/dispatch.yaml, Readers
pub(super) struct Scan {
    slot: Slot,
    reader: Reader,
    residual: Arc<Match>,
}

impl Placed for Scan {
    fn place(&self) -> Place<'_> {
        Place {
            slot: self.slot,
            at: Within::At(self.reader, &self.residual),
        }
    }
}

impl<'a> Borrow<dyn Placed + 'a> for Box<Scan> {
    fn borrow(&self) -> &(dyn Placed + 'a) {
        &**self
    }
}

impl Ord for Scan {
    fn cmp(&self, other: &Self) -> Ordering {
        (self as &dyn Placed).cmp(other)
    }
}

impl PartialOrd for Scan {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Scan {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Scan {}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Scanned {
    table: u32,
    fields: ByTable<Counted>,
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Counted {
    field: u32,
    scans: usize,
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Unordered<T>(T);

impl<T> Ord for Unordered<T> {
    fn cmp(&self, _: &Self) -> Ordering {
        Ordering::Equal
    }
}

impl<T> PartialOrd for Unordered<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> PartialEq for Unordered<T> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl<T> Eq for Unordered<T> {}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Entry<'a> {
    Table(&'a str),
    Whole(&'a str),
    WholeField(&'a str, &'a str),
    Row(Role, &'a str, &'a Arc<str>, Unordered<&'a [u32]>),
    Point(&'a str, &'a str, &'a Arc<Match>, &'a Key),
    Window(usize, Unordered<&'a Arc<ReadWindow>>),
}

impl ReadSet {
    /// docs/spec/runtime/dispatch.yaml, Readers
    fn filings<'a>(
        &'a self,
        moved: &'a BTreeMap<&str, Vec<u32>>,
    ) -> impl Iterator<Item = Entry<'a>> {
        let mut read: Vec<&str> = tables(self).collect();
        read.sort_unstable();
        read.dedup();
        let whole = self.whole.iter().flat_map(move |table| {
            named(self, table).map(move |field| Entry::WholeField(table, field))
        });
        let rows = (self.docs.iter())
            .filter_map(move |(table, ids)| Some((table, ids, moved.get(table.as_str())?)))
            .flat_map(|(table, ids, fields)| {
                ids.iter()
                    .map(move |id| Entry::Row(Role::Read, table, id, Unordered(fields.as_slice())))
            });
        let points = self.points.iter().flat_map(|point| {
            point
                .values
                .iter()
                .map(move |value| Entry::Point(&point.table, &point.field, &point.r#match, value))
        });
        let windows = self.windows.iter().enumerate();
        read.into_iter()
            .map(Entry::Table)
            .chain(self.whole.iter().map(|table| Entry::Whole(table)))
            .chain(whole)
            .chain(rows)
            .chain(
                (self.unnamed.iter()).map(|id| Entry::Row(Role::Unnamed, "", id, Unordered(&[]))),
            )
            .chain((self.paired.iter()).map(|id| Entry::Row(Role::Paired, "", id, Unordered(&[]))))
            .chain(points)
            .chain(windows.map(|(at, window)| Entry::Window(at, Unordered(window))))
    }
}

#[derive(Default)]
pub(crate) struct Readers {
    /// docs/spec/runtime/dispatch.yaml, Readers
    numbers: BTreeMap<Arc<str>, usize>,
    tables: Vec<(Arc<str>, Filers)>,
    whole: ByTable<Filers>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    whole_fields: ByTable<ByTable<Filers>>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) records: Records,
    /// docs/spec/runtime/dispatch.yaml, Readers
    field_numbers: BTreeMap<String, u32>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    scanned: ByTable<Scanned>,
    windows: ByTable<ByTable<Index>>,
}

impl Readers {
    pub(crate) fn delete(&mut self, reader: Reader, reads: &ReadSet) {
        self.refile(reader, reads, &ReadSet::empty());
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn rerun(&mut self, reader: Reader, old: &ReadSet, new: &mut ReadSet) {
        new.keep(old);
        self.refile(reader, old, new);
        self.records.share(new);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn refile(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet) {
        let moved: BTreeSet<&str> = (old.docs.keys().chain(new.docs.keys()))
            .map(String::as_str)
            .filter(|table| {
                old.docs.get(*table) != new.docs.get(*table)
                    || named(old, table).ne(named(new, table))
            })
            .collect();
        let [before, after] = [old, new].map(|reads| {
            (moved.iter())
                .map(|table| {
                    let fields = named(reads, table).map(|field| self.field(field));
                    (*table, fields.collect())
                })
                .collect::<BTreeMap<&str, Vec<u32>>>()
        });
        for side in sides(old.filings(&before), new.filings(&after), Ord::cmp) {
            match side {
                Side::Gone(at) => self.unfile(reader, &at),
                Side::Came(at) => self.file(reader, &at),
                Side::Both(Entry::Window(at, was), Entry::Window(_, now)) if was.0 != now.0 => {
                    self.unfile(reader, &Entry::Window(at, was));
                    self.file(reader, &Entry::Window(at, now));
                }
                Side::Both(Entry::Row(role, _, id, was), Entry::Row(.., now)) if was.0 != now.0 => {
                    self.records.with(id, |row| {
                        row.unfile(was.0, role, reader);
                        row.file(now.0, role, reader);
                    });
                }
                Side::Both(..) => {}
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn file(&mut self, reader: Reader, at: &Entry<'_>) {
        match *at {
            Entry::Table(table) => {
                let number = self.number(table);
                self.enter_number(reader, number);
            }
            Entry::Whole(table) => {
                self.whole
                    .entry(table.to_owned())
                    .or_default()
                    .insert(reader);
            }
            Entry::WholeField(table, field) => {
                self.whole_fields
                    .entry(table.to_owned())
                    .or_default()
                    .entry(field.to_owned())
                    .or_default()
                    .insert(reader);
            }
            Entry::Row(role, _, id, Unordered(fields)) => self.records.with(id, |row| {
                row.hold(role, reader);
                row.file(fields, role, reader);
            }),
            Entry::Point(table, field, residual, value) => {
                self.add_point(reader, (table, field, residual), value);
            }
            Entry::Window(at, Unordered(window)) => self.add_window(reader, at, window),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn unfile(&mut self, reader: Reader, at: &Entry<'_>) {
        match *at {
            Entry::Table(table) => self.leave_table(reader, table),
            Entry::Whole(table) => leave(&mut self.whole, table, reader),
            Entry::WholeField(table, field) => {
                let Some(by_field) = self.whole_fields.get_mut(table) else {
                    return;
                };
                leave(by_field, field, reader);
                if by_field.is_empty() {
                    self.whole_fields.remove(table);
                }
            }
            Entry::Row(role, _, id, Unordered(fields)) => self.records.held(id, |row| {
                row.drop(role, reader);
                row.unfile(fields, role, reader);
            }),
            Entry::Point(table, field, residual, value) => {
                self.delete_point(reader, (table, field, residual), value);
            }
            Entry::Window(at, Unordered(window)) => self.delete_window(reader, at, window),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn number(&mut self, table: &str) -> usize {
        if let Some(number) = self.numbers.get(table) {
            return *number;
        }
        let number = self.tables.len();
        let name: Arc<str> = Arc::from(table);
        self.numbers.insert(Arc::clone(&name), number);
        self.tables.push((name, Filers::default()));
        number
    }

    fn enter_number(&mut self, reader: Reader, number: usize) {
        if let Some((_, readers)) = self.tables.get_mut(number) {
            readers.insert(reader);
        }
    }

    fn leave_table(&mut self, reader: Reader, table: &str) {
        if let Some(number) = self.numbers.get(table) {
            self.leave_number(reader, *number);
        }
    }

    fn leave_number(&mut self, reader: Reader, number: usize) {
        if let Some((_, readers)) = self.tables.get_mut(number) {
            readers.remove(&reader);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn table(&self, table: &str) -> Option<&Filers> {
        self.numbers
            .get(table)
            .and_then(|number| self.tables.get(*number))
            .map(|(_, readers)| readers)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn field(&mut self, field: &str) -> u32 {
        if let Some(number) = self.field_numbers.get(field) {
            return *number;
        }
        let next = u32::try_from(self.field_numbers.len()).unwrap_or(u32::MAX);
        self.field_numbers.insert(field.to_owned(), next);
        next
    }

    fn add_point(
        &mut self,
        reader: Reader,
        (name, column, residual): (&str, &str, &Arc<Match>),
        value: &Key,
    ) {
        let table = u32::try_from(self.number(name)).unwrap_or(u32::MAX);
        let field = self.field(column);
        let mut filed = false;
        self.records.with_key(value, |row| {
            filed = row.scan(Scan {
                slot: Slot { table, field },
                reader,
                residual: Arc::clone(residual),
            });
        });
        if filed {
            self.scanned
                .entry(name.to_owned())
                .or_insert_with(|| Scanned {
                    table,
                    fields: ByTable::new(),
                })
                .fields
                .entry(column.to_owned())
                .or_insert(Counted { field, scans: 0 })
                .scans += 1;
        }
    }

    fn delete_point(
        &mut self,
        reader: Reader,
        (table, field, residual): (&str, &str, &Match),
        value: &Key,
    ) {
        let Some(scanned) = self.scanned.get_mut(table) else {
            return;
        };
        let Some(counted) = scanned.fields.get_mut(field) else {
            return;
        };
        let slot = Slot {
            table: scanned.table,
            field: counted.field,
        };
        let mut removed = false;
        self.records.held_by(value.probe(), |row| {
            removed = row.unscan(&Place {
                slot,
                at: Within::At(reader, residual),
            });
        });
        if removed {
            counted.scans -= 1;
            if counted.scans == 0 {
                scanned.fields.remove(field);
            }
            if scanned.fields.is_empty() {
                self.scanned.remove(table);
            }
        }
    }

    fn add_window(&mut self, reader: Reader, at: usize, window: &Arc<ReadWindow>) {
        self.windows
            .entry(window.table.clone())
            .or_default()
            .entry(window.index.clone())
            .or_insert_with(|| Index {
                fields: window.fields.clone(),
                readers: Intervals::default(),
            })
            .readers
            .add(Filed {
                reader,
                at,
                window: Arc::clone(window),
            });
    }

    fn delete_window(&mut self, reader: Reader, at: usize, window: &ReadWindow) {
        let Some(indexes) = self.windows.get_mut(&window.table) else {
            return;
        };
        if let Some(index) = indexes.get_mut(&window.index) {
            index.readers.delete((&window.range.lower, reader, at));
            if index.readers.is_empty() {
                indexes.remove(&window.index);
            }
        }
        if indexes.is_empty() {
            self.windows.remove(&window.table);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn reach(&self, change: &WatchChange, into: &mut Set) {
        for table in &change.tables {
            extend(into, self.table(table));
        }
        let mut keyed: Vec<&str> = Vec::new();
        for row in &change.rows {
            let table = row.table.as_str();
            if let Some(fields) = &row.fields {
                let held = self.records.get(row.id.as_str());
                let whole_by = self.whole_fields.get(table);
                for field in fields {
                    if let (Some(number), Some(held)) = (self.field_numbers.get(field), held) {
                        into.extend(held.readers(*number));
                    }
                    extend(into, whole_by.and_then(|whole_by| whole_by.get(field)));
                }
                continue;
            }
            if !keyed.contains(&table) {
                keyed.push(table);
                extend(into, self.whole.get(table));
                // docs/spec/mutations/revisions.yaml, Own
                if table == storage::REVISIONS {
                    extend(into, self.table(table));
                }
            }
            if let Some(held) = self.records.get(row.id.as_str()) {
                into.extend(held.holding(&[Role::Read, Role::Unnamed]));
            }
            if let Some(document) = &row.doc {
                self.stab(table, document, into);
            }
        }
    }

    fn stab(&self, table: &str, document: &Value, into: &mut Set) {
        let mut held = Held::new(document);
        for index in self
            .windows
            .get(table)
            .into_iter()
            .flat_map(BTreeMap::values)
        {
            let keys: Vec<_> = index
                .fields
                .iter()
                .map(|name| ColValue::of(field(document, name)))
                .collect();
            index.readers.stab(&keys, &mut |filed| {
                if !into.contains(&filed.reader) && held.meets(&filed.window.r#match) {
                    into.insert(filed.reader);
                }
            });
        }
        let Some(scanned) = self.scanned.get(table) else {
            return;
        };
        for (name, counted) in &scanned.fields {
            let value = ColValue::of(field(document, name));
            let slot = Slot {
                table: scanned.table,
                field: counted.field,
            };
            let row = self.records.find(Valued::of(&value).probe());
            for scan in row.into_iter().flat_map(|row| row.scans(slot)) {
                let reader = scan.reader;
                if !into.contains(&reader) && held.meets(&scan.residual) {
                    into.insert(reader);
                }
            }
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Held<'d, 'm> {
    document: &'d Value,
    columns: Vec<(&'m str, ColValue)>,
}

impl<'d, 'm> Held<'d, 'm> {
    const fn new(document: &'d Value) -> Self {
        Self {
            document,
            columns: Vec::new(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn meets(&mut self, matcher: &'m Match) -> bool {
        (0..matcher.range.columns()).all(|at| {
            let path = matcher.fields.get(at).map_or_default(String::as_str);
            self.column(path)
                .is_none_or(|held| matcher.range.holds(at, held))
        })
    }

    fn column(&mut self, path: &'m str) -> Option<&ColValue> {
        let at = self
            .columns
            .iter()
            .position(|(held, _)| *held == path)
            .unwrap_or_else(|| {
                self.columns
                    .push((path, ColValue::of(field(self.document, path))));
                self.columns.len() - 1
            });
        self.columns.get(at).map(|(_, column)| column)
    }
}

pub(super) fn tables(reads: &ReadSet) -> impl Iterator<Item = &str> {
    reads
        .whole
        .iter()
        .map(String::as_str)
        .chain(reads.docs.keys().map(String::as_str))
        .chain(reads.points.iter().map(|read| &*read.table))
        .chain(reads.windows.iter().map(|read| read.table.as_str()))
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn named<'a>(reads: &'a ReadSet, table: &str) -> impl Iterator<Item = &'a str> {
    reads
        .disclosed
        .iter()
        .filter(move |read| read.table == table)
        .flat_map(|read| &read.fields)
        .map(String::as_str)
}

/// docs/spec/runtime/dispatch.yaml, Readers
enum Side<T> {
    Gone(T),
    Came(T),
    Both(T, T),
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn sides<T>(
    old: impl IntoIterator<Item = T>,
    new: impl IntoIterator<Item = T>,
    order: impl Fn(&T, &T) -> Ordering,
) -> impl Iterator<Item = Side<T>> {
    let (mut olds, mut news) = (old.into_iter().peekable(), new.into_iter().peekable());
    std::iter::from_fn(move || {
        let order = match (olds.peek(), news.peek()) {
            (None, None) => return None,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(left), Some(right)) => order(left, right),
        };
        match order {
            Ordering::Less => olds.next().map(Side::Gone),
            Ordering::Greater => news.next().map(Side::Came),
            Ordering::Equal => olds
                .next()
                .zip(news.next())
                .map(|(was, now)| Side::Both(was, now)),
        }
    })
}

fn extend(into: &mut Set, readers: Option<&Filers>) {
    if let Some(readers) = readers {
        into.extend(readers);
    }
}

fn leave<K: std::borrow::Borrow<str> + Ord>(
    map: &mut BTreeMap<K, Filers>,
    key: &str,
    reader: Reader,
) {
    let Some(readers) = map.get_mut(key) else {
        return;
    };
    readers.remove(&reader);
    if readers.is_empty() {
        map.remove(key);
    }
}

impl storage::Namer for Readers {
    fn name(&mut self, table: &str, id: &Arc<str>) -> storage::Name {
        storage::Name {
            table: u32::try_from(self.number(table)).unwrap_or(u32::MAX),
            record: self.records.name(id),
        }
    }

    fn rename(&mut self, name: storage::Name) {
        self.records.rename(name.record);
    }

    fn unname(&mut self, name: storage::Name) {
        self.records.unname(name.record);
    }

    fn table(&self, name: storage::Name) -> Option<&Arc<str>> {
        self.tables.get(name.table as usize).map(|(table, _)| table)
    }

    fn id(&self, name: storage::Name) -> Option<&Arc<str>> {
        self.records.named_id(name.record)
    }
}

/// docs/spec/runtime/dispatch.yaml, Expressed
fn field<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cursor = document;
    for segment in path.split('.') {
        cursor = cursor.get(segment)?;
    }
    Some(cursor)
}
