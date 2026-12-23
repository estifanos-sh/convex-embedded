//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::WatchChange;
use storage::ColValue;
use value::Value;

use crate::handlers::tracker::{
    Key, ReadEnd, ReadMatch, ReadPoints, ReadSet, ReadShown, Valued, match_order,
};

use super::intervals::{End, Intervals};
use super::order;
use super::records::{Filers, Records, Role, Slot};

pub(crate) type Reader = u32;

struct Filed {
    reader: Reader,
    matcher: Matcher,
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Matcher {
    fields: Vec<String>,
    bounds: Vec<storage::Bound>,
}

impl Matcher {
    fn new(matcher: &ReadMatch) -> Self {
        Self {
            fields: matcher.fields.clone(),
            bounds: matcher
                .bounds
                .iter()
                .cloned()
                .map(storage::Bound::from)
                .collect(),
        }
    }
}

struct Index {
    fields: Vec<String>,
    readers: Intervals<Filed>,
}

type ByTable<T> = BTreeMap<String, T>;
type Set = BTreeSet<Reader>;
/// docs/spec/runtime/dispatch.yaml, Readers
type Shapes = BTreeMap<usize, Arc<Matcher>>;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy)]
pub(super) enum Within<'a> {
    First,
    At(Reader, &'a ReadMatch),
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
    residual: Arc<ReadMatch>,
    matcher: Arc<Matcher>,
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

#[derive(Default)]
pub(crate) struct Readers {
    /// docs/spec/runtime/dispatch.yaml, Readers
    numbers: BTreeMap<Arc<str>, usize>,
    tables: Vec<(Arc<str>, Filers)>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    marks: Vec<(usize, bool)>,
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
    /// docs/spec/runtime/dispatch.yaml, Readers
    filed: BTreeMap<(Reader, usize), (u64, Option<End>)>,
    #[cfg(feature = "counters")]
    shown_refiled: u64,
}

impl Readers {
    pub(crate) fn delete(&mut self, reader: Reader, reads: &ReadSet) {
        self.delete_read(reader, reads);
        self.delete_shown(reader, &reads.shown);
    }

    fn delete_read(&mut self, reader: Reader, reads: &ReadSet) {
        for table in tables(reads) {
            self.leave_table(reader, table);
        }
        self.delete_whole(reader, reads);
        for (table, ids) in &reads.docs {
            let named = self.fielded(reads, table);
            self.delete_rows(reader, ids.iter(), &named);
        }
        self.delete_points(reader, reads);
        self.delete_windows(reader, reads);
        self.delete_unnamed(reader, &reads.unnamed);
        for id in &reads.paired {
            self.records.held(id, |row| {
                row.drop(Role::Paired, reader);
            });
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn refile(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet, copy: bool) {
        self.refile_tables(reader, old, new);
        if old.whole != new.whole || old.disclosed != new.disclosed {
            self.delete_whole(reader, old);
            self.add_whole(reader, new);
        }
        for side in sides(&old.docs, &new.docs, |left, right| left.0.cmp(right.0)) {
            match side {
                Side::Gone((table, ids)) => {
                    let named = self.fielded(old, table);
                    self.delete_rows(reader, ids.iter(), &named);
                }
                Side::Came((table, ids)) => {
                    let named = self.fielded(new, table);
                    self.add_rows(reader, ids.iter(), &named);
                }
                Side::Both((table, left), (_, right)) => {
                    let (was, now) = (self.fielded(old, table), self.fielded(new, table));
                    if left != right {
                        let (gone, came) = differ(left, right);
                        self.delete_rows(reader, gone.iter(), &was);
                        self.add_rows(reader, came.iter(), &now);
                    }
                    if was != now {
                        let (gone, came) = differ(&was, &now);
                        let both = || left.iter().filter(|id| right.binary_search(id).is_ok());
                        self.name((reader, false), both(), &gone);
                        self.name((reader, true), both(), &came);
                    }
                }
            }
        }
        self.refile_points(reader, old, new);
        if old.windows != new.windows {
            self.delete_windows(reader, old);
            self.add_windows(reader, new);
        }
        refiled(
            &mut self.records,
            reader,
            (&old.unnamed, &new.unnamed),
            Role::Unnamed,
        );
        refiled(
            &mut self.records,
            reader,
            (&old.paired, &new.paired),
            Role::Paired,
        );
        if copy && old.shown != new.shown {
            let (gone, came) = differ_shown(&old.shown, &new.shown);
            #[cfg(feature = "counters")]
            {
                self.shown_refiled += gone
                    .iter()
                    .chain(&came)
                    .map(|shown| shown.ids.len() as u64)
                    .sum::<u64>();
            }
            self.delete_shown(reader, &gone);
            self.add_shown(reader, &came);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn refile_points(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet) {
        let mut shapes = Shapes::new();
        for side in sides(&old.points, &new.points, |left, right| left.order(right)) {
            match side {
                Side::Gone(point) => {
                    for value in &point.values {
                        self.delete_point(reader, point, value);
                    }
                }
                Side::Came(point) => {
                    for value in &point.values {
                        self.add_point(reader, point, value, &mut shapes);
                    }
                }
                Side::Both(was, now) => {
                    let (gone, came) = differ(&was.values, &now.values);
                    for value in &gone {
                        self.delete_point(reader, was, value);
                    }
                    for value in &came {
                        self.add_point(reader, now, value, &mut shapes);
                    }
                }
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn refile_tables(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet) {
        let mut marks = std::mem::take(&mut self.marks);
        for (table, read) in tables(old)
            .map(|table| (table, false))
            .chain(tables(new).map(|table| (table, true)))
        {
            marks.push((self.number(table), read));
        }
        marks.sort_unstable();
        marks.dedup();
        for group in marks.chunk_by(|left, right| left.0 == right.0) {
            match group {
                [(number, false)] => self.leave_number(reader, *number),
                [(number, true)] => self.enter_number(reader, *number),
                _ => {}
            }
        }
        marks.clear();
        self.marks = marks;
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn shown_refiled(&self) -> u64 {
        self.shown_refiled
    }

    fn add_shown(&mut self, reader: Reader, shown: &[ReadShown]) {
        for rows in shown {
            let mut numbers: Vec<u32> = rows.fields.iter().map(|field| self.field(field)).collect();
            numbers.sort_unstable();
            numbers.dedup();
            for id in &rows.ids {
                self.records
                    .with(id, |held| held.file(&numbers, Role::Shown, reader));
            }
        }
    }

    fn delete_shown(&mut self, reader: Reader, shown: &[ReadShown]) {
        for rows in shown {
            let numbers: Vec<u32> = rows
                .fields
                .iter()
                .filter_map(|field| self.field_numbers.get(field).copied())
                .collect();
            for id in &rows.ids {
                self.records.held(id, |held| {
                    held.unfile(&numbers, Role::Shown, reader);
                });
            }
        }
    }

    fn delete_unnamed(&mut self, reader: Reader, ids: &[Arc<str>]) {
        for id in ids {
            self.records.held(id, |row| {
                row.drop(Role::Unnamed, reader);
            });
        }
    }

    pub(crate) fn named(&self, id: &str, into: &mut Set) {
        into.extend(
            self.records
                .get(id)
                .into_iter()
                .flat_map(|row| row.holding(&[Role::Unnamed])),
        );
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) fn paired(&self, id: &str, into: &mut Set) {
        into.extend(
            self.records
                .get(id)
                .into_iter()
                .flat_map(|row| row.holding(&[Role::Paired])),
        );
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
    fn table(&self, table: &str) -> Option<&Filers> {
        self.numbers
            .get(table)
            .and_then(|number| self.tables.get(*number))
            .map(|(_, readers)| readers)
    }

    fn add_whole(&mut self, reader: Reader, reads: &ReadSet) {
        for table in &reads.whole {
            self.whole.entry(table.clone()).or_default().insert(reader);
            for field in named(reads, table) {
                self.whole_fields
                    .entry(table.clone())
                    .or_default()
                    .entry(field.clone())
                    .or_default()
                    .insert(reader);
            }
        }
    }

    fn delete_whole(&mut self, reader: Reader, reads: &ReadSet) {
        for table in &reads.whole {
            leave(&mut self.whole, table, reader);
            let Some(by_field) = self.whole_fields.get_mut(table) else {
                continue;
            };
            for field in named(reads, table) {
                leave(by_field, field, reader);
            }
            if by_field.is_empty() {
                self.whole_fields.remove(table);
            }
        }
    }

    fn add_rows<'a>(
        &mut self,
        reader: Reader,
        ids: impl Iterator<Item = &'a Arc<str>>,
        named: &[u32],
    ) {
        for id in ids {
            self.records.with(id, |row| {
                row.hold(Role::Read, reader);
                row.file(named, Role::Read, reader);
            });
        }
    }

    fn delete_rows<'a>(
        &mut self,
        reader: Reader,
        ids: impl Iterator<Item = &'a Arc<str>>,
        named: &[u32],
    ) {
        for id in ids {
            self.records.held(id, |row| {
                row.drop(Role::Read, reader);
                row.unfile(named, Role::Read, reader);
            });
        }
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

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn fielded(&mut self, reads: &ReadSet, table: &str) -> Vec<u32> {
        let mut numbers: Vec<u32> = named(reads, table)
            .into_iter()
            .map(|field| self.field(field))
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn name<'a>(
        &mut self,
        (reader, enters): (Reader, bool),
        ids: impl Iterator<Item = &'a Arc<str>>,
        named: &[u32],
    ) {
        if named.is_empty() {
            return;
        }
        for id in ids {
            if enters {
                self.records
                    .with(id, |row| row.file(named, Role::Read, reader));
            } else {
                self.records
                    .held(id, |row| row.unfile(named, Role::Read, reader));
            }
        }
    }

    fn add_point(&mut self, reader: Reader, point: &ReadPoints, value: &Key, shapes: &mut Shapes) {
        let matcher = Arc::clone(
            shapes
                .entry(Arc::as_ptr(&point.r#match).addr())
                .or_insert_with(|| Arc::new(Matcher::new(&point.r#match))),
        );
        let table = u32::try_from(self.number(&point.table)).unwrap_or(u32::MAX);
        let field = self.field(&point.field);
        let mut filed = false;
        self.records.with_key(value, |row| {
            filed = row.scan(Scan {
                slot: Slot { table, field },
                reader,
                residual: Arc::clone(&point.r#match),
                matcher,
            });
        });
        if filed {
            self.scanned
                .entry(point.table.to_string())
                .or_insert_with(|| Scanned {
                    table,
                    fields: ByTable::new(),
                })
                .fields
                .entry(point.field.to_string())
                .or_insert(Counted { field, scans: 0 })
                .scans += 1;
        }
    }

    fn delete_points(&mut self, reader: Reader, reads: &ReadSet) {
        for point in &reads.points {
            for value in &point.values {
                self.delete_point(reader, point, value);
            }
        }
    }

    fn delete_point(&mut self, reader: Reader, point: &ReadPoints, value: &Key) {
        let Some(scanned) = self.scanned.get_mut(&*point.table) else {
            return;
        };
        let Some(counted) = scanned.fields.get_mut(&*point.field) else {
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
                at: Within::At(reader, &point.r#match),
            });
        });
        if removed {
            counted.scans -= 1;
            if counted.scans == 0 {
                scanned.fields.remove(&*point.field);
            }
            if scanned.fields.is_empty() {
                self.scanned.remove(&*point.table);
            }
        }
    }

    fn add_windows(&mut self, reader: Reader, reads: &ReadSet) {
        for (at, window) in reads.windows.iter().enumerate() {
            let lower = window.lower.as_ref().map(end);
            let index = self
                .windows
                .entry(window.table.clone())
                .or_default()
                .entry(window.index.clone())
                .or_insert_with(|| Index {
                    fields: window.fields.clone(),
                    readers: Intervals::default(),
                });
            let id = index.readers.add(
                Filed {
                    reader,
                    matcher: Matcher::new(&window.r#match),
                },
                lower.clone(),
                window.upper.as_ref().map(end),
            );
            self.filed.insert((reader, at), (id, lower));
        }
    }

    fn delete_windows(&mut self, reader: Reader, reads: &ReadSet) {
        for (at, window) in reads.windows.iter().enumerate() {
            let Some((id, lower)) = self.filed.remove(&(reader, at)) else {
                continue;
            };
            let Some(indexes) = self.windows.get_mut(&window.table) else {
                continue;
            };
            if let Some(index) = indexes.get_mut(&window.index) {
                index.readers.delete(id, lower.as_ref());
                if index.readers.len() == 0 {
                    indexes.remove(&window.index);
                }
            }
            if indexes.is_empty() {
                self.windows.remove(&window.table);
            }
        }
    }
    pub(crate) fn stabs(&self, table: &str) -> bool {
        self.windows.contains_key(table) || self.scanned.contains_key(table)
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
                .map(|field| ColValue::of(order::field(document, field)))
                .collect();
            index.readers.stab(&keys, &mut |filed| {
                if !into.contains(&filed.reader) && held.meets(&filed.matcher) {
                    into.insert(filed.reader);
                }
            });
        }
        let Some(scanned) = self.scanned.get(table) else {
            return;
        };
        for (field, counted) in &scanned.fields {
            let value = ColValue::of(order::field(document, field));
            let slot = Slot {
                table: scanned.table,
                field: counted.field,
            };
            let row = self.records.find(Valued::of(&value).probe());
            for scan in row.into_iter().flat_map(|row| row.scans(slot)) {
                let reader = scan.reader;
                if !into.contains(&reader) && held.meets(&scan.matcher) {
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
    fn meets(&mut self, matcher: &'m Matcher) -> bool {
        matcher.bounds.iter().enumerate().all(|(at, bound)| {
            let path = matcher.fields.get(at).map_or_default(String::as_str);
            self.column(path).is_none_or(|held| bound.holds(held))
        })
    }

    fn column(&mut self, path: &'m str) -> Option<&ColValue> {
        let at = self
            .columns
            .iter()
            .position(|(held, _)| *held == path)
            .unwrap_or_else(|| {
                self.columns
                    .push((path, ColValue::of(order::field(self.document, path))));
                self.columns.len() - 1
            });
        self.columns.get(at).map(|(_, column)| column)
    }
}

fn end(end: &ReadEnd) -> End {
    End {
        key: end.key.iter().cloned().map(ColValue::from).collect(),
        after: end.after,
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
fn named<'a>(reads: &'a ReadSet, table: &str) -> Vec<&'a String> {
    reads
        .disclosed
        .iter()
        .filter(|read| read.table == table)
        .flat_map(|read| &read.fields)
        .collect()
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn differ<T: Ord + Clone>(old: &[T], new: &[T]) -> (Vec<T>, Vec<T>) {
    differ_by(old, new, Ord::cmp)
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

/// docs/spec/runtime/dispatch.yaml, Readers
fn differ_shown(old: &[ReadShown], new: &[ReadShown]) -> (Vec<ReadShown>, Vec<ReadShown>) {
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    let part = |rows: &ReadShown, ids: Vec<Arc<str>>| ReadShown {
        table: Arc::clone(&rows.table),
        fields: rows.fields.clone(),
        ids: ids.into_boxed_slice(),
    };
    for side in sides(old, new, |left, right| left.order(right)) {
        match side {
            Side::Gone(was) => gone.push(was.clone()),
            Side::Came(now) => came.push(now.clone()),
            Side::Both(was, now) => {
                let (left, right) = differ(&was.ids, &now.ids);
                if !left.is_empty() {
                    gone.push(part(was, left));
                }
                if !right.is_empty() {
                    came.push(part(now, right));
                }
            }
        }
    }
    (gone, came)
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn differ_by<T: Clone + PartialEq>(
    old: &[T],
    new: &[T],
    order: impl Fn(&T, &T) -> Ordering,
) -> (Vec<T>, Vec<T>) {
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    for side in sides(old, new, |left, right| order(left, right)) {
        match side {
            Side::Gone(was) => gone.push(was.clone()),
            Side::Came(now) => came.push(now.clone()),
            Side::Both(was, now) => {
                if was != now {
                    gone.push(was.clone());
                    came.push(now.clone());
                }
            }
        }
    }
    (gone, came)
}

fn extend(into: &mut Set, readers: Option<&Filers>) {
    if let Some(readers) = readers {
        into.extend(readers);
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn refiled(
    records: &mut Records,
    reader: Reader,
    (old, new): (&[Arc<str>], &[Arc<str>]),
    role: Role,
) {
    if old == new {
        return;
    }
    let (gone, came) = differ(old, new);
    for id in &gone {
        records.held(id, |row| row.drop(role, reader));
    }
    for id in &came {
        records.with(id, |row| row.hold(role, reader));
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

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub struct Refiled {
    readers: Readers,
    old: ReadSet,
    new: ReadSet,
}

#[cfg(feature = "counters")]
impl Refiled {
    #[must_use]
    pub fn new(rows: usize) -> Self {
        let read = |fields: &[&str]| ReadSet {
            docs: BTreeMap::from([
                (
                    "rows".to_owned(),
                    (0..rows)
                        .map(|at| Arc::from(at.to_string()))
                        .collect::<BTreeSet<Arc<str>>>()
                        .into_iter()
                        .collect(),
                ),
                ("notes".to_owned(), Box::from([Arc::from("held")])),
            ]),
            disclosed: vec![crate::handlers::tracker::ReadFields {
                table: "notes".to_owned(),
                fields: fields.iter().map(|field| (*field).to_owned()).collect(),
            }],
            ..ReadSet::empty()
        };
        let old = read(&["body"]);
        let mut readers = Readers::default();
        readers.refile(1, &ReadSet::empty(), &old, false);
        Self {
            readers,
            old,
            new: read(&["body", "title"]),
        }
    }

    pub fn refile(&mut self) {
        self.readers.refile(1, &self.old, &self.new, false);
        self.readers.refile(1, &self.new, &self.old, false);
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub struct Pointed {
    points: u32,
}

#[cfg(feature = "counters")]
impl Pointed {
    #[must_use]
    pub const fn new(points: u32) -> Self {
        Self { points }
    }

    fn scan(second: u32) -> crate::handlers::tracker::Match {
        let eq = |value: f64| storage::Bound::Eq {
            value: ColValue::of(Some(&Value::Float64(value))),
        };
        crate::handlers::tracker::Match {
            fields: vec!["space".to_owned(), "rank".to_owned()],
            bounds: vec![eq(1.0), eq(f64::from(second))],
        }
    }

    fn shaped() -> u64 {
        crate::SHAPED.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn tracker(&self) -> crate::handlers::tracker::Tracker {
        let mut tracker = crate::handlers::tracker::Tracker::default();
        for second in (0..self.points).rev() {
            tracker.scan(
                "pages",
                Self::scan(second),
                "space",
                ColValue::of(Some(&Value::Float64(1.0))),
            );
        }
        tracker
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn wired(&self) -> u64 {
        let tracker = self.tracker();
        let before = Self::shaped();
        drop(tracker.wire());
        Self::shaped() - before
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn closed(&self) -> u64 {
        let one = Self { points: 1 }.tracker().wire().0;
        let mut readers = Readers::default();
        for reader in 0..self.points {
            readers.refile(reader, &ReadSet::empty(), &one, false);
        }
        let before = Self::shaped();
        for reader in (0..self.points).rev() {
            readers.refile(reader, &one, &ReadSet::empty(), false);
        }
        Self::shaped() - before
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub struct Sparse {
    watches: u32,
}

#[cfg(feature = "counters")]
impl Sparse {
    #[must_use]
    pub const fn new(watches: u32) -> Self {
        Self { watches }
    }

    fn held() -> u64 {
        crate::HELD.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn read() -> ReadSet {
        ReadSet {
            docs: BTreeMap::from([("notes".to_owned(), Box::from([Arc::from("held")]))]),
            ..ReadSet::empty()
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Unreturned
    #[must_use]
    pub fn heard(&self) -> (u64, usize) {
        let mut readers = Readers::default();
        let read = Self::read();
        for watch in 0..self.watches {
            readers.refile(watch, &ReadSet::empty(), &read, false);
        }
        readers.records.hear("held", None, self.watches);
        let before = Self::held();
        let heard = readers.records.heard("held").count();
        (Self::held() - before, heard)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn reached(&self) -> (u64, usize) {
        let mut readers = Readers::default();
        for watch in 0..self.watches {
            readers.records.hear("held", None, watch);
        }
        readers.refile(self.watches, &ReadSet::empty(), &Self::read(), false);
        let change = WatchChange {
            tables: Vec::new(),
            rows: vec![binding::WatchedDoc {
                table: "notes".to_owned(),
                id: "held".to_owned(),
                doc: None,
                fields: None,
            }],
        };
        let mut into = Set::new();
        let before = Self::held();
        readers.reach(&change, &mut into);
        (Self::held() - before, into.len())
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn scanned(&self) -> (u64, usize) {
        let value = |value: f64| Value::Float64(value);
        let read = |field: &str| {
            let mut tracker = crate::handlers::tracker::Tracker::default();
            tracker.scan(
                "notes",
                crate::handlers::tracker::Match {
                    fields: vec![field.to_owned()],
                    bounds: vec![storage::Bound::Eq {
                        value: ColValue::of(Some(&value(1.0))),
                    }],
                },
                field,
                ColValue::of(Some(&value(1.0))),
            );
            tracker.wire().0
        };
        let mut readers = Readers::default();
        let (many, one, after) = (read("b"), read("a"), read("c"));
        for watch in 0..self.watches {
            readers.refile(watch, &ReadSet::empty(), &many, false);
        }
        readers.refile(self.watches, &ReadSet::empty(), &one, false);
        readers.refile(self.watches + 1, &ReadSet::empty(), &after, false);
        let mut document = value::Object::new();
        for (field, held) in [("a", 1.0), ("b", 2.0), ("c", 2.0)] {
            document.insert(field, value(held));
        }
        let mut into = Set::new();
        let shaped = || crate::SHAPED.load(std::sync::atomic::Ordering::Relaxed);
        let before = shaped();
        readers.stab("notes", &Value::Object(document), &mut into);
        (shaped() - before, into.len())
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub struct Windowed {
    _reads: ReadSet,
    _readers: Readers,
}

#[cfg(feature = "counters")]
impl Windowed {
    fn read(width: usize, row: &str, ranks: &[f64]) -> ReadSet {
        let text = || ColValue::Text("w".repeat(width));
        let end = |side: i8| {
            Some(crate::handlers::meter::End {
                key: vec![text()],
                side,
            })
        };
        let mut tracker = crate::handlers::tracker::Tracker::default();
        tracker.doc("notes", row);
        tracker.range(
            "notes",
            "by_title",
            vec!["title".to_owned()],
            crate::handlers::meter::Interval {
                lower: end(-1),
                upper: end(1),
            },
            crate::handlers::tracker::Match {
                fields: vec!["title".to_owned()],
                bounds: vec![storage::Bound::Eq { value: text() }],
            },
        );
        for rank in ranks {
            let rank = ColValue::Real(*rank);
            let bounds = vec![
                storage::Bound::Eq {
                    value: rank.clone(),
                },
                storage::Bound::Eq { value: text() },
            ];
            tracker.scan(
                "notes",
                crate::handlers::tracker::Match {
                    fields: vec!["rank".to_owned(), "title".to_owned()],
                    bounds,
                },
                "rank",
                rank,
            );
        }
        tracker.wire().0
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    #[must_use]
    pub fn read_alone(width: usize) -> Self {
        Self {
            _reads: Self::read(width, "first", &[1.0]),
            _readers: Readers::default(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn filed(width: usize) -> Self {
        let reads = Self::read(width, "first", &[1.0]);
        let mut readers = Readers::default();
        readers.refile(1, &ReadSet::empty(), &reads, false);
        Self {
            _reads: reads,
            _readers: readers,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn rerun(width: usize) -> Self {
        let Self {
            _reads: last,
            _readers: mut readers,
        } = Self::filed(width);
        let mut reads = Self::read(width, "second", &[1.0, 2.0]);
        readers.refile(1, &last, &reads, false);
        readers.records.share(&mut reads);
        Self {
            _reads: reads,
            _readers: readers,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/runtime/dispatch.yaml, Readers
#[cfg(feature = "counters")]
pub struct Fields {
    fields: u32,
}

#[cfg(feature = "counters")]
impl Fields {
    #[must_use]
    pub const fn new(fields: u32) -> Self {
        Self { fields }
    }

    fn read(&self, prefix: &str) -> ReadSet {
        ReadSet {
            docs: BTreeMap::from([("notes".to_owned(), Box::from([Arc::from("held")]))]),
            disclosed: vec![crate::handlers::tracker::ReadFields {
                table: "notes".to_owned(),
                fields: (0..self.fields).map(|at| format!("{prefix}{at}")).collect(),
            }],
            ..ReadSet::empty()
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn narrow(&self) -> u64 {
        let read = |at: u32| ReadSet {
            docs: BTreeMap::from([("notes".to_owned(), Box::from([Arc::from("held")]))]),
            disclosed: vec![crate::handlers::tracker::ReadFields {
                table: "notes".to_owned(),
                fields: vec![format!("a{at}")],
            }],
            shown: vec![ReadShown {
                table: Arc::from("notes"),
                fields: Box::from([format!("s{at}")]),
                ids: Box::from([Arc::from("held")]),
            }],
            ..ReadSet::empty()
        };
        let reads: Vec<ReadSet> = (0..self.fields).map(read).collect();
        let mut readers = Readers::default();
        let before = crate::FIELDED.load(std::sync::atomic::Ordering::Relaxed);
        for (at, reads) in (0..self.fields).zip(&reads) {
            readers.refile(at, &ReadSet::empty(), reads, true);
        }
        for (at, reads) in (0..self.fields).zip(&reads) {
            readers.delete(at, reads);
        }
        crate::FIELDED.load(std::sync::atomic::Ordering::Relaxed) - before
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    #[must_use]
    pub fn touched(&self) -> u64 {
        let (first, second) = (self.read("a"), self.read("b"));
        let change = WatchChange {
            tables: Vec::new(),
            rows: vec![binding::WatchedDoc {
                table: "notes".to_owned(),
                id: "held".to_owned(),
                doc: None,
                fields: Some((0..self.fields).map(|at| format!("b{at}")).collect()),
            }],
        };
        let mut readers = Readers::default();
        let before = crate::FIELDED.load(std::sync::atomic::Ordering::Relaxed);
        readers.refile(1, &ReadSet::empty(), &first, false);
        readers.refile(1, &first, &second, false);
        readers.reach(&change, &mut Set::new());
        readers.refile(1, &second, &ReadSet::empty(), false);
        crate::FIELDED.load(std::sync::atomic::Ordering::Relaxed) - before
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
