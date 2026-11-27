//! The readers of each table, row, scan equality and window of index keys, so a change reaches
//! exactly the readers its write set hits without visiting any other: each entry carries what
//! decides a hit on it, the reader's disclosed fields for a row and the scan's predicate for an
//! equality or a window.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{Scalar, WatchChange};
use storage::ColValue;
use value::Value;

use crate::few::Few;
use crate::handlers::tracker::{ReadEnd, ReadMatch, ReadPoint, ReadSet, ReadShown};

use super::intervals::{End, Intervals};
use super::order;

pub(crate) type Reader = u32;

struct Filed {
    reader: Reader,
    matcher: Matcher,
}

/// A [`ReadMatch`] converted once when filed, so no write converts it per candidate.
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

    /// Whether this is the conversion of `matcher`.
    fn converts(&self, matcher: &ReadMatch) -> bool {
        self.fields == matcher.fields
            && self.bounds.len() == matcher.bounds.len()
            && self
                .bounds
                .iter()
                .zip(&matcher.bounds)
                .all(|(held, read)| match (held, read) {
                    (storage::Bound::Eq { value: held }, binding::Bound::Eq { value: read }) => {
                        same(held, read)
                    }
                    (
                        storage::Bound::Range {
                            lower,
                            lower_inclusive,
                            upper,
                            upper_inclusive,
                        },
                        binding::Bound::Range {
                            lower: read_lower,
                            lower_inclusive: read_lower_inclusive,
                            upper: read_upper,
                            upper_inclusive: read_upper_inclusive,
                        },
                    ) => {
                        lower_inclusive == read_lower_inclusive
                            && upper_inclusive == read_upper_inclusive
                            && limit(lower.as_ref(), read_lower.as_ref())
                            && limit(upper.as_ref(), read_upper.as_ref())
                    }
                    _ => false,
                })
    }
}

fn limit(held: Option<&ColValue>, read: Option<&Scalar>) -> bool {
    match (held, read) {
        (Some(held), Some(read)) => same(held, read),
        (None, None) => true,
        _ => false,
    }
}

fn same(held: &ColValue, read: &Scalar) -> bool {
    match (held, read) {
        (ColValue::Null, Scalar::Null)
        | (ColValue::Undefined, Scalar::Undefined)
        | (ColValue::PendingCommitTs, Scalar::CommitTs) => true,
        (ColValue::Text(held), Scalar::Text { value }) => held == value,
        (ColValue::Real(held), Scalar::Real { value }) => held.to_bits() == value.to_bits(),
        (ColValue::Integer(held), Scalar::Int { value }) => held == value,
        (ColValue::Bool(held), Scalar::Bool { value }) => held == value,
        (ColValue::Compound(held), Scalar::Compound { value }) => {
            storage::query::compare(Some(held), Some(value)).is_eq()
        }
        _ => false,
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
type ByField = Vec<(String, Filers)>;
type Scans = BTreeMap<Vec<u8>, BTreeMap<Reader, Vec<Matcher>>>;

#[derive(Default)]
pub(crate) struct Readers {
    tables: ByTable<Filers>,
    whole: ByTable<Filers>,
    /// The readers of each table read wholesale by each collaborative field they disclosed of it:
    /// a change to some of a row's collaborative fields moves no key, so only these see it.
    whole_fields: ByTable<ByTable<Filers>>,
    rows: ByTable<ByRow<Filers>>,
    /// The readers of each row by each collaborative field they disclosed of its table.
    fields: ByTable<ByRow<ByField>>,
    points: ByTable<ByTable<Scans>>,
    windows: ByTable<ByTable<Index>>,
    /// The id each window was filed under and its lower end, so it leaves exactly that.
    filed: BTreeMap<(Reader, usize), (u64, Option<End>)>,
    /// docs/spec/storage/ids.md, Unnamed
    unnamed: ByRow<Filers>,
    /// docs/spec/queries/watches.yaml, Copied
    shown: ByTable<ByRow<ByField>>,
    #[cfg(feature = "counters")]
    shown_refiled: u64,
}

impl Readers {
    fn add_read(&mut self, reader: Reader, reads: &ReadSet) {
        for table in tables(reads) {
            self.enter_table(reader, table);
        }
        self.add_whole(reader, reads);
        for read in &reads.docs {
            let named = named(reads, &read.table);
            self.add_rows(reader, &read.table, &read.ids, &named);
        }
        self.add_points(reader, reads);
        self.add_windows(reader, reads);
        self.add_unnamed(reader, &reads.unnamed);
    }

    pub(crate) fn delete(&mut self, reader: Reader, reads: &ReadSet) {
        self.delete_read(reader, reads);
        self.delete_shown(reader, &reads.shown);
    }

    fn delete_read(&mut self, reader: Reader, reads: &ReadSet) {
        for table in tables(reads) {
            leave(&mut self.tables, table, reader);
        }
        self.delete_whole(reader, reads);
        for read in &reads.docs {
            let named = named(reads, &read.table);
            self.delete_rows(reader, &read.table, &read.ids, &named);
        }
        self.delete_points(reader, reads);
        self.delete_windows(reader, reads);
        self.delete_unnamed(reader, &reads.unnamed);
    }

    /// Moves `reader` from what `old` read to what `new` read, touching only what differs: a rerun
    /// that reads the rows it read before re-files none of them. A `new` that is not a copy's
    /// leaves the copy's `shown` filed, which only the next copy replaces.
    pub(crate) fn refile(&mut self, reader: Reader, old: &ReadSet, new: &ReadSet, copy: bool) {
        if old.disclosed != new.disclosed {
            self.delete_read(reader, old);
            self.add_read(reader, new);
            if copy {
                self.delete_shown(reader, &old.shown);
                self.add_shown(reader, &new.shown);
            }
            return;
        }
        let before: BTreeSet<&str> = tables(old).collect();
        let after: BTreeSet<&str> = tables(new).collect();
        for table in before.difference(&after) {
            leave(&mut self.tables, table, reader);
        }
        for table in after.difference(&before) {
            self.enter_table(reader, table);
        }
        if old.whole != new.whole {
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
                (Some(left), Some(right)) => left.table.cmp(&right.table),
            };
            match order {
                Ordering::Less => {
                    if let Some(read) = olds.next() {
                        let named = named(old, &read.table);
                        self.delete_rows(reader, &read.table, &read.ids, &named);
                    }
                }
                Ordering::Greater => {
                    if let Some(read) = news.next() {
                        let named = named(new, &read.table);
                        self.add_rows(reader, &read.table, &read.ids, &named);
                    }
                }
                Ordering::Equal => {
                    let (Some(left), Some(right)) = (olds.next(), news.next()) else {
                        break;
                    };
                    if left.ids != right.ids {
                        let named = named(new, &right.table);
                        let (gone, came) = differ(&left.ids, &right.ids);
                        self.delete_rows(reader, &left.table, &gone, &named);
                        self.add_rows(reader, &right.table, &came, &named);
                    }
                }
            }
        }
        let mut olds = old.points.iter().peekable();
        let mut news = new.points.iter().peekable();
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
                        self.add_point(reader, point);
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
        if old.unnamed != new.unnamed {
            let (gone, came) = differ(&old.unnamed, &new.unnamed);
            self.delete_unnamed(reader, &gone);
            self.add_unnamed(reader, &came);
        }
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

    #[cfg(feature = "counters")]
    pub(crate) const fn shown_refiled(&self) -> u64 {
        self.shown_refiled
    }

    fn add_shown(&mut self, reader: Reader, rows: &[ReadShown]) {
        for row in rows {
            let by_field = self
                .shown
                .entry(row.table.clone())
                .or_default()
                .entry(Arc::clone(&row.id))
                .or_default();
            for field in &row.fields {
                if let Some((_, readers)) = by_field.iter_mut().find(|(held, _)| held == field) {
                    readers.insert(reader);
                } else {
                    by_field.push((field.clone(), Filers::one(reader)));
                }
            }
        }
    }

    fn delete_shown(&mut self, reader: Reader, rows: &[ReadShown]) {
        for row in rows {
            let Some(by_row) = self.shown.get_mut(&row.table) else {
                continue;
            };
            if let Some(by_field) = by_row.get_mut(&row.id) {
                for (_, readers) in by_field.iter_mut() {
                    readers.remove(&reader);
                }
                by_field.retain(|(_, readers)| !readers.is_empty());
                if by_field.is_empty() {
                    by_row.remove(&row.id);
                }
            }
            if by_row.is_empty() {
                self.shown.remove(&row.table);
            }
        }
    }

    fn add_unnamed(&mut self, reader: Reader, ids: &[Arc<str>]) {
        for id in ids {
            self.unnamed
                .entry(Arc::clone(id))
                .or_default()
                .insert(reader);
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

    fn enter_table(&mut self, reader: Reader, table: &str) {
        if let Some(readers) = self.tables.get_mut(table) {
            readers.insert(reader);
        } else {
            self.tables.insert(table.to_owned(), Filers::one(reader));
        }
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

    fn add_rows(&mut self, reader: Reader, table: &str, ids: &[Arc<str>], named: &[&String]) {
        let rows = self.rows.entry(table.to_owned()).or_default();
        for id in ids {
            rows.entry(Arc::clone(id)).or_default().insert(reader);
        }
        if named.is_empty() {
            return;
        }
        let by_row = self.fields.entry(table.to_owned()).or_default();
        for id in ids {
            let by_field = by_row.entry(Arc::clone(id)).or_default();
            for field in named {
                if let Some((_, readers)) = by_field.iter_mut().find(|(held, _)| held == *field) {
                    readers.insert(reader);
                } else {
                    by_field.push(((*field).clone(), Filers::one(reader)));
                }
            }
        }
    }

    fn delete_rows(&mut self, reader: Reader, table: &str, ids: &[Arc<str>], named: &[&String]) {
        if let Some(rows) = self.rows.get_mut(table) {
            for id in ids {
                leave(rows, id, reader);
            }
            if rows.is_empty() {
                self.rows.remove(table);
            }
        }
        let Some(by_row) = self.fields.get_mut(table) else {
            return;
        };
        for id in ids {
            let Some(by_field) = by_row.get_mut(id) else {
                continue;
            };
            for field in named {
                if let Some((_, readers)) = by_field.iter_mut().find(|(held, _)| held == *field) {
                    readers.remove(&reader);
                }
            }
            by_field.retain(|(_, readers)| !readers.is_empty());
            if by_field.is_empty() {
                by_row.remove(id);
            }
        }
        if by_row.is_empty() {
            self.fields.remove(table);
        }
    }

    fn add_points(&mut self, reader: Reader, reads: &ReadSet) {
        for point in &reads.points {
            self.add_point(reader, point);
        }
    }

    fn add_point(&mut self, reader: Reader, point: &ReadPoint) {
        let value = ColValue::from(point.value.clone());
        self.points
            .entry(point.table.clone())
            .or_default()
            .entry(point.field.clone())
            .or_default()
            .entry(key(&value))
            .or_default()
            .entry(reader)
            .or_default()
            .push(Matcher::new(&point.r#match));
    }

    fn delete_points(&mut self, reader: Reader, reads: &ReadSet) {
        for point in &reads.points {
            self.delete_point(reader, point);
        }
    }

    fn delete_point(&mut self, reader: Reader, point: &ReadPoint) {
        let value = key(&ColValue::from(point.value.clone()));
        let Some(fields) = self.points.get_mut(&point.table) else {
            return;
        };
        if let Some(values) = fields.get_mut(&point.field) {
            if let Some(entries) = values.get_mut(&value) {
                if let Some(matchers) = entries.get_mut(&reader) {
                    if let Some(at) = matchers
                        .iter()
                        .position(|held| held.converts(&point.r#match))
                    {
                        matchers.swap_remove(at);
                    }
                    if matchers.is_empty() {
                        entries.remove(&reader);
                    }
                }
                if entries.is_empty() {
                    values.remove(&value);
                }
            }
            if values.is_empty() {
                fields.remove(&point.field);
            }
        }
        if fields.is_empty() {
            self.points.remove(&point.table);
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

    /// Adds to `into` every reader whose read set `change` hits.
    pub(crate) fn reach(&self, change: &WatchChange, into: &mut Set) {
        for table in &change.tables {
            extend(into, self.tables.get(table));
        }
        let mut keyed: Vec<&str> = Vec::new();
        for row in &change.rows {
            let table = row.table.as_str();
            if let Some(fields) = &row.fields {
                let by_field = self
                    .fields
                    .get(table)
                    .and_then(|by_row| by_row.get(row.id.as_str()));
                let whole_by = self.whole_fields.get(table);
                let shown = self
                    .shown
                    .get(table)
                    .and_then(|by_row| by_row.get(row.id.as_str()));
                for field in fields {
                    extend(
                        into,
                        shown.and_then(|shown| {
                            shown
                                .iter()
                                .find(|(held, _)| held == field)
                                .map(|(_, readers)| readers)
                        }),
                    );
                    extend(
                        into,
                        by_field.and_then(|by_field| {
                            by_field
                                .iter()
                                .find(|(held, _)| held == field)
                                .map(|(_, readers)| readers)
                        }),
                    );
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
                self.rows
                    .get(table)
                    .and_then(|held| held.get(row.id.as_str())),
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
            for (reader, matchers) in values.get(&key(&value)).into_iter().flatten() {
                if !into.contains(reader) && matchers.iter().any(|matcher| held.meets(matcher)) {
                    into.insert(*reader);
                }
            }
        }
    }
}

/// A written document's columns, each decoded once per write however many candidates read it.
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

    /// Whether the document meets every bound of `matcher` on its index fields.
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

/// A column's identity: equal keys exactly when [`ColValue::compare`] finds the values equal.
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

fn tables(reads: &ReadSet) -> impl Iterator<Item = &str> {
    reads
        .whole
        .iter()
        .map(String::as_str)
        .chain(reads.docs.iter().map(|read| read.table.as_str()))
        .chain(reads.points.iter().map(|read| read.table.as_str()))
        .chain(reads.windows.iter().map(|read| read.table.as_str()))
}

/// The collaborative fields `reads` disclosed of `table`, found once per table read.
fn named<'a>(reads: &'a ReadSet, table: &str) -> Vec<&'a String> {
    reads
        .disclosed
        .iter()
        .filter(|read| read.table == table)
        .flat_map(|read| &read.fields)
        .collect()
}

/// The ids only `old` holds and those only `new` holds, both sorted.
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

/// The rows only `old` holds and those only `new` holds, a row whose shown fields changed in both,
/// all sorted by table and id.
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
