//! The readers of each table, row, scan equality and window of index keys, so a change reaches
//! exactly the readers its write set hits without visiting any other: each entry carries what
//! decides a hit on it, the reader's disclosed fields for a row and the scan's predicate for an
//! equality or a window.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use binding::{Bound, ReadEnd, ReadMatch, ReadSet};
use storage::ColValue;
use value::Value;

use super::change::Change;
use super::intervals::{End, Intervals};
use super::order;

pub(crate) type Reader = u32;

struct Filed {
    reader: Reader,
    matcher: ReadMatch,
}

struct Index {
    fields: Vec<String>,
    readers: Intervals<Filed>,
}

type ByTable<T> = BTreeMap<String, T>;
type Set = BTreeSet<Reader>;
type Scans = BTreeMap<Vec<u8>, BTreeMap<(Reader, usize), ReadMatch>>;

#[derive(Default)]
pub(crate) struct Readers {
    tables: ByTable<Set>,
    whole: ByTable<Set>,
    /// The readers of each table read wholesale by each collaborative field they disclosed of it:
    /// a change to some of a row's collaborative fields moves no key, so only these see it.
    whole_fields: ByTable<ByTable<Set>>,
    rows: ByTable<ByTable<Set>>,
    /// The readers of each row by each collaborative field they disclosed of its table.
    fields: ByTable<ByTable<ByTable<Set>>>,
    points: ByTable<ByTable<Scans>>,
    windows: ByTable<ByTable<Index>>,
    /// The id each window was filed under and its lower end, so it leaves exactly that.
    filed: BTreeMap<(Reader, usize), (u64, Option<End>)>,
}

impl Readers {
    pub(crate) fn add(&mut self, reader: Reader, reads: &ReadSet) {
        for table in tables(reads) {
            self.tables
                .entry(table.to_owned())
                .or_default()
                .insert(reader);
        }
        for table in &reads.whole {
            self.whole.entry(table.clone()).or_default().insert(reader);
            for field in disclosed(reads, table) {
                self.whole_fields
                    .entry(table.clone())
                    .or_default()
                    .entry(field.clone())
                    .or_default()
                    .insert(reader);
            }
        }
        for read in &reads.docs {
            let rows = self.rows.entry(read.table.clone()).or_default();
            for id in &read.ids {
                rows.entry(id.clone()).or_default().insert(reader);
            }
            let named: Vec<&String> = disclosed(reads, &read.table).collect();
            if named.is_empty() {
                continue;
            }
            let by_row = self.fields.entry(read.table.clone()).or_default();
            for id in &read.ids {
                let by_field = by_row.entry(id.clone()).or_default();
                for field in &named {
                    by_field.entry((*field).clone()).or_default().insert(reader);
                }
            }
        }
        for (at, point) in reads.points.iter().enumerate() {
            let value = ColValue::from(point.value.clone());
            self.points
                .entry(point.table.clone())
                .or_default()
                .entry(point.field.clone())
                .or_default()
                .entry(key(&value))
                .or_default()
                .insert((reader, at), point.r#match.clone());
        }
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
                    matcher: window.r#match.clone(),
                },
                lower.clone(),
                window.upper.as_ref().map(end),
            );
            self.filed.insert((reader, at), (id, lower));
        }
    }

    pub(crate) fn delete(&mut self, reader: Reader, reads: &ReadSet) {
        for table in tables(reads) {
            leave(&mut self.tables, table, reader);
        }
        for table in &reads.whole {
            leave(&mut self.whole, table, reader);
            let Some(by_field) = self.whole_fields.get_mut(table) else {
                continue;
            };
            for field in disclosed(reads, table) {
                leave(by_field, field, reader);
            }
            if by_field.is_empty() {
                self.whole_fields.remove(table);
            }
        }
        for read in &reads.docs {
            if let Some(rows) = self.rows.get_mut(&read.table) {
                for id in &read.ids {
                    leave(rows, id, reader);
                }
                if rows.is_empty() {
                    self.rows.remove(&read.table);
                }
            }
            let Some(by_row) = self.fields.get_mut(&read.table) else {
                continue;
            };
            for id in &read.ids {
                let Some(by_field) = by_row.get_mut(id) else {
                    continue;
                };
                for field in disclosed(reads, &read.table) {
                    leave(by_field, field, reader);
                }
                if by_field.is_empty() {
                    by_row.remove(id);
                }
            }
            if by_row.is_empty() {
                self.fields.remove(&read.table);
            }
        }
        for (at, point) in reads.points.iter().enumerate() {
            let value = key(&ColValue::from(point.value.clone()));
            let Some(fields) = self.points.get_mut(&point.table) else {
                continue;
            };
            if let Some(values) = fields.get_mut(&point.field) {
                if let Some(entries) = values.get_mut(&value) {
                    entries.remove(&(reader, at));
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

    /// Whether a changed row of `table` needs its after image to reach the readers: some reader
    /// scanned or paged it, and so is hit only when the row's keys fall inside its read.
    pub(crate) fn stabs(&self, table: &str) -> bool {
        self.windows.contains_key(table) || self.points.contains_key(table)
    }

    /// Adds to `into` every reader whose read set `change` hits.
    pub(crate) fn reach(&self, change: &Change, into: &mut Set) {
        for table in &change.tables {
            extend(into, self.tables.get(table));
        }
        for (table, rows) in &change.rows {
            if change.tables.contains(table) {
                continue;
            }
            let held = self.rows.get(table);
            let by_row = self.fields.get(table);
            let whole_by = self.whole_fields.get(table);
            let narrowed = change.fields.get(table);
            let mut keyed = false;
            for (id, document) in rows {
                if let Some(fields) = narrowed.and_then(|narrowed| narrowed.get(id)) {
                    let by_field = by_row.and_then(|by_row| by_row.get(id));
                    for field in fields {
                        extend(into, by_field.and_then(|by_field| by_field.get(field)));
                        extend(into, whole_by.and_then(|whole_by| whole_by.get(field)));
                    }
                    continue;
                }
                if !keyed {
                    keyed = true;
                    extend(into, self.whole.get(table));
                }
                extend(into, held.and_then(|held| held.get(id)));
                if let Some(document) = document {
                    self.stab(table, document, into);
                }
            }
        }
    }

    fn stab(&self, table: &str, document: &Value, into: &mut Set) {
        let mut stabbed: Vec<(Reader, &ReadMatch)> = Vec::new();
        for index in self
            .windows
            .get(table)
            .into_iter()
            .flat_map(BTreeMap::values)
        {
            let Some(keys) = index
                .fields
                .iter()
                .map(|field| order::column(document, field))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            index.readers.stab(&keys, &mut |filed| {
                stabbed.push((filed.reader, &filed.matcher));
            });
        }
        for (field, values) in self.points.get(table).into_iter().flatten() {
            let Some(value) = order::column(document, field) else {
                continue;
            };
            for ((reader, _), matcher) in values.get(&key(&value)).into_iter().flatten() {
                stabbed.push((*reader, matcher));
            }
        }
        for (reader, matcher) in stabbed {
            if !into.contains(&reader) && matches(matcher, document) {
                into.insert(reader);
            }
        }
    }
}

/// Whether `document` meets every bound of `matcher` on its index fields. A field no column can
/// hold meets it: the read is then reached, never missed.
fn matches(matcher: &ReadMatch, document: &Value) -> bool {
    matcher.bounds.iter().enumerate().all(|(at, bound)| {
        let path = matcher.fields.get(at).map_or("", String::as_str);
        let Some(held) = order::column(document, path) else {
            return true;
        };
        match bound {
            Bound::Eq { value } => {
                order::compare(&held, &ColValue::from(value.clone())) == Ordering::Equal
            }
            Bound::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                let low = lower.as_ref().map_or(Ordering::Greater, |lower| {
                    order::compare(&held, &ColValue::from(lower.clone()))
                });
                let high = upper.as_ref().map_or(Ordering::Less, |upper| {
                    order::compare(&held, &ColValue::from(upper.clone()))
                });
                (if *lower_inclusive {
                    low != Ordering::Less
                } else {
                    low == Ordering::Greater
                }) && (if *upper_inclusive {
                    high != Ordering::Greater
                } else {
                    high == Ordering::Less
                })
            }
        }
    })
}

fn end(end: &ReadEnd) -> End {
    End {
        key: end.key.iter().cloned().map(ColValue::from).collect(),
        after: end.after,
    }
}

/// A column's identity: equal keys exactly when [`order::compare`] finds the values equal.
fn key(value: &ColValue) -> Vec<u8> {
    match value {
        ColValue::Undefined => vec![0],
        ColValue::Null => vec![1],
        ColValue::Integer(value) => [&[2][..], &value.to_be_bytes()].concat(),
        ColValue::PendingCommitTs => [&[2][..], &i64::MAX.to_be_bytes()].concat(),
        ColValue::Real(value) => [&[3][..], &value.to_bits().to_be_bytes()].concat(),
        ColValue::Bool(value) => vec![4, u8::from(*value)],
        ColValue::Text(value) => [&[5][..], value.as_bytes()].concat(),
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

fn disclosed<'a>(reads: &'a ReadSet, table: &'a str) -> impl Iterator<Item = &'a String> {
    reads
        .disclosed
        .iter()
        .filter(move |read| read.table == table)
        .flat_map(|read| &read.fields)
}

fn extend(into: &mut Set, readers: Option<&Set>) {
    if let Some(readers) = readers {
        into.extend(readers);
    }
}

fn leave(map: &mut ByTable<Set>, key: &str, reader: Reader) {
    let Some(readers) = map.get_mut(key) else {
        return;
    };
    readers.remove(&reader);
    if readers.is_empty() {
        map.remove(key);
    }
}
