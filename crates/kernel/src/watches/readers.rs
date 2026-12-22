//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::WatchChange;
use storage::ColValue;
use value::Value;

use crate::few::Few;
use crate::handlers::tracker::{ReadEnd, ReadMatch, ReadPoint, ReadSet, ReadShown, match_order};

use super::intervals::{End, Intervals};
use super::order;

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
type ByRow<T> = BTreeMap<Arc<str>, T>;
type Set = BTreeSet<Reader>;
type Filers = Few<Reader>;
/// docs/spec/runtime/dispatch.yaml, Readers
type Scans = BTreeMap<Box<[u8]>, Few<Scan>>;
/// docs/spec/runtime/dispatch.yaml, Readers
type Shapes = BTreeMap<usize, Arc<Matcher>>;

/// docs/spec/runtime/dispatch.yaml, Readers
struct Point {
    reader: Reader,
    residual: Arc<ReadMatch>,
}

impl Ord for Point {
    fn cmp(&self, other: &Self) -> Ordering {
        #[cfg(feature = "counters")]
        crate::SHAPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.reader
            .cmp(&other.reader)
            .then_with(|| match_order(&self.residual, &other.residual))
    }
}

impl PartialOrd for Point {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Point {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Point {}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Scan {
    point: Point,
    matcher: Arc<Matcher>,
}

impl Borrow<Point> for Scan {
    fn borrow(&self) -> &Point {
        &self.point
    }
}

impl Ord for Scan {
    fn cmp(&self, other: &Self) -> Ordering {
        self.point.cmp(&other.point)
    }
}

impl PartialOrd for Scan {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Scan {
    fn eq(&self, other: &Self) -> bool {
        self.point == other.point
    }
}

impl Eq for Scan {}

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
#[derive(Default)]
struct Row {
    readers: Filers,
    /// docs/spec/runtime/dispatch.yaml, Readers
    fields: Vec<(u32, Filers)>,
    /// docs/spec/queries/watches.yaml, Copied
    shown: Vec<(u32, Filers)>,
}

impl Row {
    const fn is_empty(&self) -> bool {
        self.readers.is_empty() && self.fields.is_empty() && self.shown.is_empty()
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn file(by_field: &mut Vec<(u32, Filers)>, field: u32, reader: Reader) {
    if let Some((_, readers)) = by_field.iter_mut().find(|(held, _)| *held == field) {
        readers.insert(reader);
    } else {
        by_field.reserve_exact(1);
        by_field.push((field, Filers::one(reader)));
    }
}

#[derive(Default)]
pub(crate) struct Readers {
    /// docs/spec/runtime/dispatch.yaml, Readers
    numbers: ByTable<usize>,
    tables: Vec<Filers>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    marks: Vec<(usize, bool)>,
    whole: ByTable<Filers>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    whole_fields: ByTable<ByTable<Filers>>,
    rows: Vec<ByRow<Row>>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    field_numbers: BTreeMap<String, u32>,
    points: ByTable<ByTable<Scans>>,
    windows: ByTable<ByTable<Index>>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    filed: BTreeMap<(Reader, usize), (u64, Option<End>)>,
    /// docs/spec/storage/ids.md, Unnamed
    unnamed: ByRow<Filers>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    paired: ByRow<Filers>,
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
            self.delete_rows(reader, table, ids.iter(), &named);
        }
        self.delete_points(reader, reads);
        self.delete_windows(reader, reads);
        self.delete_unnamed(reader, &reads.unnamed);
        for id in &reads.paired {
            leave(&mut self.paired, id, reader);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn refile(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet, copy: bool) {
        self.refile_tables(reader, old, new);
        if old.whole != new.whole || old.disclosed != new.disclosed {
            self.delete_whole(reader, old);
            self.add_whole(reader, new);
        }
        let mut olds = old.docs.iter().peekable();
        let mut news = new.docs.iter().peekable();
        loop {
            let order = match (olds.peek(), news.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(left), Some(right)) => left.0.cmp(right.0),
            };
            match order {
                Ordering::Less => {
                    if let Some((table, ids)) = olds.next() {
                        let named = self.fielded(old, table);
                        self.delete_rows(reader, table, ids.iter(), &named);
                    }
                }
                Ordering::Greater => {
                    if let Some((table, ids)) = news.next() {
                        let named = self.fielded(new, table);
                        self.add_rows(reader, table, ids.iter(), &named);
                    }
                }
                Ordering::Equal => {
                    let (Some((table, left)), Some((_, right))) = (olds.next(), news.next()) else {
                        break;
                    };
                    let (was, now) = (self.fielded(old, table), self.fielded(new, table));
                    if left != right {
                        self.delete_rows(reader, table, left.difference(right), &was);
                        self.add_rows(reader, table, right.difference(left), &now);
                    }
                    if was != now {
                        let gone: Vec<u32> = was
                            .iter()
                            .copied()
                            .filter(|field| !now.contains(field))
                            .collect();
                        let came: Vec<u32> = now
                            .iter()
                            .copied()
                            .filter(|field| !was.contains(field))
                            .collect();
                        let number = self.number(table);
                        self.name((reader, false), number, left.intersection(right), &gone);
                        self.name((reader, true), number, left.intersection(right), &came);
                    }
                }
            }
        }
        let mut olds = old.points.iter().peekable();
        let mut news = new.points.iter().peekable();
        let mut shapes = Shapes::new();
        loop {
            let order = match (olds.peek(), news.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(left), Some(right)) => left.order(right),
            };
            match order {
                Ordering::Less => {
                    if let Some(point) = olds.next() {
                        self.delete_point(reader, point);
                    }
                }
                Ordering::Greater => {
                    if let Some(point) = news.next() {
                        self.add_point(reader, point, &mut shapes);
                    }
                }
                Ordering::Equal => {
                    olds.next();
                    news.next();
                }
            }
        }
        if old.windows != new.windows {
            self.delete_windows(reader, old);
            self.add_windows(reader, new);
        }
        refiled(&mut self.unnamed, reader, &old.unnamed, &new.unnamed);
        refiled(&mut self.paired, reader, &old.paired, &new.paired);
        if copy && old.shown != new.shown {
            let (gone, came) = differ_shown(&old.shown, &new.shown);
            #[cfg(feature = "counters")]
            {
                self.shown_refiled += (gone.len() + came.len()) as u64;
            }
            self.delete_shown(reader, &gone);
            self.add_shown(reader, &came);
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

    fn add_shown(&mut self, reader: Reader, rows: &[ReadShown]) {
        for row in rows {
            let numbers: Vec<u32> = row.fields.iter().map(|field| self.field(field)).collect();
            let number = self.number(&row.table);
            let Some(by_row) = self.rows.get_mut(number) else {
                continue;
            };
            let held = by_row.entry(Arc::clone(&row.id)).or_default();
            for field in numbers {
                file(&mut held.shown, field, reader);
            }
        }
    }

    fn delete_shown(&mut self, reader: Reader, rows: &[ReadShown]) {
        for row in rows {
            let Some(by_row) = self
                .numbers
                .get(&*row.table)
                .and_then(|number| self.rows.get_mut(*number))
            else {
                continue;
            };
            let Some(held) = by_row.get_mut(&row.id) else {
                continue;
            };
            held.shown.retain_mut(|(_, readers)| {
                readers.remove(&reader);
                !readers.is_empty()
            });
            if held.is_empty() {
                by_row.remove(&row.id);
            }
        }
    }

    fn delete_unnamed(&mut self, reader: Reader, ids: &[Arc<str>]) {
        for id in ids {
            leave(&mut self.unnamed, id, reader);
        }
    }

    pub(crate) fn named(&self, id: &str, into: &mut Set) {
        extend(into, self.unnamed.get(id));
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) fn paired(&self, id: &str, into: &mut Set) {
        extend(into, self.paired.get(id));
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn number(&mut self, table: &str) -> usize {
        if let Some(number) = self.numbers.get(table) {
            return *number;
        }
        let number = self.tables.len();
        self.numbers.insert(table.to_owned(), number);
        self.tables.push(Filers::default());
        self.rows.push(ByRow::new());
        number
    }

    fn enter_number(&mut self, reader: Reader, number: usize) {
        if let Some(readers) = self.tables.get_mut(number) {
            readers.insert(reader);
        }
    }

    fn leave_table(&mut self, reader: Reader, table: &str) {
        if let Some(number) = self.numbers.get(table) {
            self.leave_number(reader, *number);
        }
    }

    fn leave_number(&mut self, reader: Reader, number: usize) {
        if let Some(readers) = self.tables.get_mut(number) {
            readers.remove(&reader);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn table(&self, table: &str) -> Option<&Filers> {
        self.numbers
            .get(table)
            .and_then(|number| self.tables.get(*number))
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn rows_of(&self, table: &str) -> Option<&ByRow<Row>> {
        self.numbers
            .get(table)
            .and_then(|number| self.rows.get(*number))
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
        table: &str,
        ids: impl Iterator<Item = &'a Arc<str>> + Clone,
        named: &[u32],
    ) {
        let number = self.number(table);
        if let Some(rows) = self.rows.get_mut(number) {
            for id in ids.clone() {
                rows.entry(Arc::clone(id))
                    .or_default()
                    .readers
                    .insert(reader);
            }
        }
        self.name((reader, true), number, ids, named);
    }

    fn delete_rows<'a>(
        &mut self,
        reader: Reader,
        table: &str,
        ids: impl Iterator<Item = &'a Arc<str>> + Clone,
        named: &[u32],
    ) {
        let Some(number) = self.numbers.get(table).copied() else {
            return;
        };
        if let Some(rows) = self.rows.get_mut(number) {
            for id in ids.clone() {
                if let Some(row) = rows.get_mut(&**id) {
                    row.readers.remove(&reader);
                    if row.is_empty() {
                        rows.remove(&**id);
                    }
                }
            }
        }
        self.name((reader, false), number, ids, named);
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
        named(reads, table)
            .into_iter()
            .map(|field| self.field(field))
            .collect()
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn name<'a>(
        &mut self,
        (reader, enters): (Reader, bool),
        number: usize,
        ids: impl Iterator<Item = &'a Arc<str>>,
        named: &[u32],
    ) {
        if named.is_empty() {
            return;
        }
        let Some(by_row) = self.rows.get_mut(number) else {
            return;
        };
        for id in ids {
            if enters {
                let row = by_row.entry(Arc::clone(id)).or_default();
                for field in named {
                    file(&mut row.fields, *field, reader);
                }
                continue;
            }
            let Some(row) = by_row.get_mut(&**id) else {
                continue;
            };
            row.fields.retain_mut(|(field, readers)| {
                if named.contains(field) {
                    readers.remove(&reader);
                }
                !readers.is_empty()
            });
            if row.is_empty() {
                by_row.remove(&**id);
            }
        }
    }

    fn add_point(&mut self, reader: Reader, point: &ReadPoint, shapes: &mut Shapes) {
        let matcher = Arc::clone(
            shapes
                .entry(Arc::as_ptr(&point.r#match).addr())
                .or_insert_with(|| Arc::new(Matcher::new(&point.r#match))),
        );
        let value = ColValue::from(point.value.clone());
        self.points
            .entry(point.table.to_string())
            .or_default()
            .entry(point.field.to_string())
            .or_default()
            .entry(key(&value).into_boxed_slice())
            .or_default()
            .insert(Scan {
                point: Point {
                    reader,
                    residual: Arc::clone(&point.r#match),
                },
                matcher,
            });
    }

    fn delete_points(&mut self, reader: Reader, reads: &ReadSet) {
        for point in &reads.points {
            self.delete_point(reader, point);
        }
    }

    fn delete_point(&mut self, reader: Reader, point: &ReadPoint) {
        let value = key(&ColValue::from(point.value.clone()));
        let Some(fields) = self.points.get_mut(&*point.table) else {
            return;
        };
        if let Some(values) = fields.get_mut(&*point.field) {
            if let Some(entries) = values.get_mut(value.as_slice()) {
                entries.remove(&Point {
                    reader,
                    residual: Arc::clone(&point.r#match),
                });
                if entries.is_empty() {
                    values.remove(value.as_slice());
                }
            }
            if values.is_empty() {
                fields.remove(&*point.field);
            }
        }
        if fields.is_empty() {
            self.points.remove(&*point.table);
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
        self.windows.contains_key(table) || self.points.contains_key(table)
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
                let held = self
                    .rows_of(table)
                    .and_then(|by_row| by_row.get(row.id.as_str()));
                let whole_by = self.whole_fields.get(table);
                for field in fields {
                    if let (Some(number), Some(held)) = (self.field_numbers.get(field), held) {
                        for by_field in [&held.shown, &held.fields] {
                            extend(
                                into,
                                by_field
                                    .iter()
                                    .find(|(at, _)| at == number)
                                    .map(|(_, readers)| readers),
                            );
                        }
                    }
                    extend(into, whole_by.and_then(|whole_by| whole_by.get(field)));
                }
                continue;
            }
            if !keyed.contains(&table) {
                keyed.push(table);
                extend(into, self.whole.get(table));
            }
            extend(
                into,
                self.rows_of(table)
                    .and_then(|held| held.get(row.id.as_str()))
                    .map(|held| &held.readers),
            );
            extend(into, self.unnamed.get(row.id.as_str()));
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
        for (field, values) in self.points.get(table).into_iter().flatten() {
            let value = ColValue::of(order::field(document, field));
            for scan in values.get(key(&value).as_slice()).into_iter().flatten() {
                let reader = scan.point.reader;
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

/// docs/spec/runtime/dispatch.yaml, Readers
fn key(value: &ColValue) -> Vec<u8> {
    match value {
        ColValue::Undefined => vec![0],
        ColValue::Null => vec![1],
        ColValue::Integer(value) => [&[2][..], &value.to_be_bytes()].concat(),
        ColValue::PendingCommitTs => [&[2][..], &i64::MAX.to_be_bytes()].concat(),
        ColValue::Real(value) => [&[3][..], &value.to_bits().to_be_bytes()].concat(),
        ColValue::Bool(value) => vec![4, u8::from(*value)],
        ColValue::Text(value) => [&[5][..], value.as_bytes()].concat(),
        ColValue::Compound(_) => value.encode_key(),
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
fn differ(old: &[Arc<str>], new: &[Arc<str>]) -> (Vec<Arc<str>>, Vec<Arc<str>>) {
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (old.iter().peekable(), new.iter().peekable());
    loop {
        match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(id), None) => {
                gone.push(Arc::clone(id));
                left.next();
            }
            (None, Some(id)) => {
                came.push(Arc::clone(id));
                right.next();
            }
            (Some(a), Some(b)) => match a.cmp(b) {
                Ordering::Less => {
                    gone.push(Arc::clone(a));
                    left.next();
                }
                Ordering::Greater => {
                    came.push(Arc::clone(b));
                    right.next();
                }
                Ordering::Equal => {
                    left.next();
                    right.next();
                }
            },
        }
    }
    (gone, came)
}

/// docs/spec/runtime/dispatch.yaml, Readers
fn differ_shown(old: &[ReadShown], new: &[ReadShown]) -> (Vec<ReadShown>, Vec<ReadShown>) {
    let (mut gone, mut came) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (old.iter().peekable(), new.iter().peekable());
    loop {
        match (left.peek(), right.peek()) {
            (None, None) => break,
            (Some(row), None) => {
                gone.push((*row).clone());
                left.next();
            }
            (None, Some(row)) => {
                came.push((*row).clone());
                right.next();
            }
            (Some(a), Some(b)) => match a.table.cmp(&b.table).then_with(|| a.id.cmp(&b.id)) {
                Ordering::Less => {
                    gone.push((*a).clone());
                    left.next();
                }
                Ordering::Greater => {
                    came.push((*b).clone());
                    right.next();
                }
                Ordering::Equal => {
                    if a != b {
                        gone.push((*a).clone());
                        came.push((*b).clone());
                    }
                    left.next();
                    right.next();
                }
            },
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
fn refiled(by: &mut ByRow<Filers>, reader: Reader, old: &[Arc<str>], new: &[Arc<str>]) {
    if old == new {
        return;
    }
    let (gone, came) = differ(old, new);
    for id in &gone {
        leave(by, id, reader);
    }
    for id in came {
        by.entry(id).or_default().insert(reader);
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
                    (0..rows).map(|at| Arc::from(at.to_string())).collect(),
                ),
                ("notes".to_owned(), BTreeSet::from([Arc::from("held")])),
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
