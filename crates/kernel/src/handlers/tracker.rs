//! docs/spec/runtime/dispatch.yaml, Tracked

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::Scalar;
use storage::{Bound, ColValue};
use value::Value;

use super::cursor::{Cursor, Place, Position};

use super::meter::{End, Interval};

/// docs/spec/storage/ids.md, Unnamed, Unlanded
#[derive(Clone, PartialEq)]
pub(crate) struct ReadSet {
    pub(crate) whole: Vec<String>,
    pub(crate) docs: Ids,
    pub(crate) disclosed: Vec<ReadFields>,
    pub(crate) points: Vec<ReadPoints>,
    pub(crate) windows: Vec<ReadWindow>,
    pub(crate) unnamed: Vec<Arc<str>>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) paired: Vec<Arc<str>>,
    pub(crate) shown: Vec<ReadShown>,
}

impl ReadSet {
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&str, &str)> {
        self.docs
            .iter()
            .flat_map(|(table, ids)| ids.iter().map(move |id| (table.as_str(), &**id)))
    }

    pub(crate) const fn empty() -> Self {
        Self {
            whole: Vec::new(),
            docs: BTreeMap::new(),
            disclosed: Vec::new(),
            points: Vec::new(),
            windows: Vec::new(),
            unnamed: Vec::new(),
            paired: Vec::new(),
            shown: Vec::new(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn reaches(&self, tables: &BTreeSet<String>) -> bool {
        self.whole.iter().any(|table| tables.contains(table))
            || self.docs.keys().any(|table| tables.contains(table))
            || self.points.iter().any(|read| tables.contains(&*read.table))
            || self.windows.iter().any(|read| tables.contains(&read.table))
    }

    pub(crate) fn join(&mut self, copied: Copied) {
        type Grouped = BTreeMap<(Arc<str>, BTreeSet<String>), Vec<Arc<str>>>;
        let mut shown = Grouped::new();
        let mut tables: BTreeMap<String, Arc<str>> = BTreeMap::new();
        let mut joined: BTreeMap<String, Vec<Arc<str>>> = BTreeMap::new();
        for ((table, id), fields) in copied.rows {
            joined
                .entry(table.clone())
                .or_default()
                .push(Arc::clone(&id));
            if fields.is_empty() {
                continue;
            }
            let table = if let Some(shared) = tables.get(&table) {
                Arc::clone(shared)
            } else {
                let shared: Arc<str> = Arc::from(table.as_str());
                tables.insert(table, Arc::clone(&shared));
                shared
            };
            shown.entry((table, fields)).or_default().push(id);
        }
        self.shown = shown
            .into_iter()
            .map(|((table, fields), ids)| ReadShown {
                table,
                fields: fields.into_iter().collect(),
                ids: ids.into_boxed_slice(),
            })
            .collect();
        for (table, mut ids) in joined {
            if let Some(held) = self.docs.remove(&table) {
                ids.extend(held);
            }
            ids.sort_unstable();
            ids.dedup();
            self.docs.insert(table, ids.into_boxed_slice());
        }
    }
}

/// docs/spec/queries/watches.yaml, Copied
#[derive(Default)]
pub(crate) struct Copied {
    rows: BTreeMap<(String, Arc<str>), BTreeSet<String>>,
}

impl Copied {
    pub(crate) fn row<'f>(&mut self, table: &str, id: &str, fields: impl Iterator<Item = &'f str>) {
        let shown = self
            .rows
            .entry((table.to_owned(), Arc::from(id)))
            .or_default();
        shown.extend(fields.map(str::to_owned));
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// docs/spec/queries/watches.yaml, Copied; docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone, PartialEq)]
pub(crate) struct ReadShown {
    pub(crate) table: Arc<str>,
    pub(crate) fields: Box<[String]>,
    pub(crate) ids: Box<[Arc<str>]>,
}

impl ReadShown {
    pub(crate) fn order(&self, other: &Self) -> Ordering {
        self.table
            .cmp(&other.table)
            .then_with(|| self.fields.cmp(&other.fields))
    }
}

/// docs/spec/runtime/dispatch.yaml, Ends
#[derive(Clone, PartialEq)]
pub(crate) struct ReadEnd {
    pub(crate) key: Vec<Scalar>,
    pub(crate) after: bool,
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone, PartialEq)]
pub(crate) struct ReadMatch {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<binding::Bound>,
}

/// docs/spec/runtime/dispatch.yaml, Tracked
pub(crate) type Docs = BTreeMap<String, BTreeSet<Arc<str>>>;
/// docs/spec/runtime/dispatch.yaml, Tracked
pub(crate) type Ids = BTreeMap<String, Box<[Arc<str>]>>;

#[derive(Clone, PartialEq)]
pub(crate) struct ReadFields {
    pub(crate) table: String,
    pub(crate) fields: Vec<String>,
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum KeyOf<S, B> {
    Text(S),
    Value(B),
}

/// docs/spec/runtime/dispatch.yaml, Readers
pub(crate) type Key = KeyOf<Arc<str>, Arc<[u8]>>;
/// docs/spec/runtime/dispatch.yaml, Readers
pub(crate) type Valued<'v> = KeyOf<&'v str, Vec<u8>>;
/// docs/spec/runtime/dispatch.yaml, Readers
pub(crate) type Probe<'a> = KeyOf<&'a str, &'a [u8]>;

impl<S: AsRef<str>, B: AsRef<[u8]>> KeyOf<S, B> {
    pub(crate) fn probe(&self) -> Probe<'_> {
        match self {
            Self::Text(text) => KeyOf::Text(text.as_ref()),
            Self::Value(bytes) => KeyOf::Value(bytes.as_ref()),
        }
    }
}

impl Probe<'_> {
    pub(crate) fn key(self) -> Key {
        match self {
            Self::Text(text) => KeyOf::Text(Arc::from(text)),
            Self::Value(bytes) => KeyOf::Value(Arc::from(bytes)),
        }
    }
}

impl<'v> Valued<'v> {
    pub(crate) fn of(value: &'v ColValue) -> Self {
        let bytes = match value {
            ColValue::Text(text) => return Self::Text(text),
            ColValue::Undefined => vec![0],
            ColValue::Null => vec![1],
            ColValue::Integer(value) => [&[2][..], &value.to_be_bytes()].concat(),
            ColValue::PendingCommitTs => [&[2][..], &i64::MAX.to_be_bytes()].concat(),
            ColValue::Real(value) => [&[3][..], &value.to_bits().to_be_bytes()].concat(),
            ColValue::Bool(value) => vec![4, u8::from(*value)],
            ColValue::Compound(_) => value.encode_key(),
        };
        Self::Value(bytes)
    }
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone, PartialEq)]
pub(crate) struct ReadPoints {
    pub(crate) table: Arc<str>,
    pub(crate) field: Arc<str>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) r#match: Arc<ReadMatch>,
    /// docs/spec/runtime/dispatch.yaml, Tracked, Readers
    pub(crate) values: Box<[Key]>,
}

impl ReadPoints {
    pub(crate) fn order(&self, other: &Self) -> Ordering {
        self.table
            .cmp(&other.table)
            .then_with(|| self.field.cmp(&other.field))
            .then_with(|| match_order(&self.r#match, &other.r#match))
    }
}

pub(crate) fn match_order(left: &ReadMatch, right: &ReadMatch) -> Ordering {
    #[cfg(feature = "counters")]
    crate::SHAPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    left.fields.cmp(&right.fields).then_with(|| {
        left.bounds
            .iter()
            .zip(&right.bounds)
            .map(|(left, right)| bound_order(left, right))
            .find(|order| order.is_ne())
            .unwrap_or_else(|| left.bounds.len().cmp(&right.bounds.len()))
    })
}

fn scalar_order(left: &Scalar, right: &Scalar) -> Ordering {
    const fn rank(scalar: &Scalar) -> u8 {
        match scalar {
            Scalar::Null => 0,
            Scalar::Undefined => 1,
            Scalar::Text { .. } => 2,
            Scalar::Real { .. } => 3,
            Scalar::Int { .. } => 4,
            Scalar::Bool { .. } => 5,
            Scalar::CommitTs => 6,
            Scalar::Compound { .. } => 7,
        }
    }
    match (left, right) {
        (Scalar::Text { value: left }, Scalar::Text { value: right }) => left.cmp(right),
        (Scalar::Real { value: left }, Scalar::Real { value: right }) => left.total_cmp(right),
        (Scalar::Int { value: left }, Scalar::Int { value: right }) => left.cmp(right),
        (Scalar::Bool { value: left }, Scalar::Bool { value: right }) => left.cmp(right),
        (Scalar::Compound { value: left }, Scalar::Compound { value: right }) => {
            storage::query::compare(Some(left), Some(right))
        }
        _ => rank(left).cmp(&rank(right)),
    }
}

fn limit_order(left: Option<&Scalar>, right: Option<&Scalar>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => scalar_order(left, right),
        _ => left.is_some().cmp(&right.is_some()),
    }
}

fn bound_order(left: &binding::Bound, right: &binding::Bound) -> Ordering {
    use binding::Bound::{Eq, Range};
    match (left, right) {
        (Eq { value: left }, Eq { value: right }) => scalar_order(left, right),
        (
            Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            },
            Range {
                lower: other_lower,
                lower_inclusive: other_lower_inclusive,
                upper: other_upper,
                upper_inclusive: other_upper_inclusive,
            },
        ) => limit_order(lower.as_ref(), other_lower.as_ref())
            .then_with(|| lower_inclusive.cmp(other_lower_inclusive))
            .then_with(|| limit_order(upper.as_ref(), other_upper.as_ref()))
            .then_with(|| upper_inclusive.cmp(other_upper_inclusive)),
        (Eq { .. }, Range { .. }) => Ordering::Less,
        (Range { .. }, Eq { .. }) => Ordering::Greater,
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct ReadWindow {
    pub(crate) table: String,
    pub(crate) index: String,
    pub(crate) fields: Vec<String>,
    pub(crate) lower: Option<ReadEnd>,
    pub(crate) upper: Option<ReadEnd>,
    pub(crate) r#match: ReadMatch,
}

/// docs/spec/runtime/dispatch.yaml, Tracked, Pinned
#[derive(Clone)]
pub(crate) struct Paged {
    /// docs/spec/runtime/dispatch.yaml, Tracked, Pinned
    pub(crate) key: String,
    pub(crate) continue_cursor: String,
    pub(crate) is_done: bool,
    /// docs/spec/runtime/dispatch.yaml, Tracked, Pinned
    pub(crate) pinned: bool,
    pub(crate) fields: Vec<String>,
    /// docs/spec/runtime/dispatch.yaml, Tracked, Pinned
    pub(crate) equal: Vec<ColValue>,
    pub(crate) scope: String,
    /// docs/spec/runtime/dispatch.yaml, Tracked, Pinned
    pub(crate) window: Option<(usize, bool)>,
    /// docs/spec/runtime/client.yaml, Scanned
    pub(crate) cut: bool,
    /// docs/spec/queries/pagination.yaml, Split
    pub(crate) split: Option<String>,
}

impl Paged {
    /// docs/spec/runtime/dispatch.yaml, Pinned; docs/spec/sync/pages.yaml, Stand
    pub(crate) fn ended_at(&self, ended: &str, run: Option<Position>) -> Option<Cursor> {
        let (sealed, key) = opened(ended)?;
        if let Some(key) = key {
            return self.stood(key, sealed);
        }
        let start = self.key.split_once('\0').map_or_default(|(_, start)| start);
        let position = match run {
            Some(run) => Place::At(run),
            None if start.is_empty() => Place::Start,
            None => Cursor::decode(start)?.position,
        };
        Some(Cursor::sealed(&self.scope, position, sealed))
    }

    /// docs/spec/sync/pages.yaml, Stand
    pub(crate) fn split_at(&self, split: &str) -> Option<Cursor> {
        match opened(split)? {
            (sealed, Some(key)) => self.stood(key, sealed),
            (sealed, None) => Some(Cursor::sealed(&self.scope, Place::Unplaced, sealed)),
        }
    }

    fn stood(&self, key: &storage::json::Raw, sealed: String) -> Option<Cursor> {
        let key = storage::json::array(key.get()).ok()?;
        if self.equal.len() + key.len() != self.fields.len() {
            return None;
        }
        let mut values = self.equal.clone();
        for entry in key {
            let entry = storage::json::array(entry.get()).ok()?;
            values.push(match entry.first() {
                None => ColValue::Undefined,
                Some(value) => ColValue::from(Some(storage::json::value(value.get()).ok()?)),
            });
        }
        let position = self.fields.iter().cloned().zip(values).collect();
        Some(Cursor::sealed(&self.scope, Place::At(position), sealed))
    }
}

/// docs/spec/sync/pages.yaml, Stand
fn opened(ended: &str) -> Option<(String, Option<&storage::json::Raw>)> {
    let body = storage::json::object(ended).ok()?;
    let Value::String(sealed) = storage::json::value(body.get("e")?.get()).ok()? else {
        return None;
    };
    Some((sealed, body.get("k").copied()))
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone)]
pub(crate) struct Match {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
}

#[derive(Default)]
pub(crate) struct Tracker {
    whole: BTreeSet<String>,
    docs: Docs,
    points: Vec<(String, String, ColValue, Match)>,
    windows: Vec<(String, String, Vec<String>, Interval, Match)>,
    disclosed: BTreeMap<String, BTreeSet<String>>,
    unnamed: BTreeSet<String>,
    paired: BTreeSet<String>,
    pub(crate) pages: Vec<Paged>,
    pub(crate) waiting: bool,
    /// docs/spec/runtime/dispatch.yaml, Tracked, Readback
    pub(crate) foreign: bool,
    pub(crate) unreturned: bool,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) returned: Option<rustc_hash::FxHashSet<Arc<str>>>,
    /// docs/spec/runtime/dispatch.yaml, Tracked; docs/spec/fields/sealed.yaml, Served
    pub(crate) opened: super::Opened,
    pub(crate) misses: BTreeSet<String>,
}

impl Tracker {
    pub(crate) fn table(&mut self, table: &str) {
        self.whole.insert(table.to_owned());
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn rows(&mut self) -> Docs {
        std::mem::take(&mut self.docs)
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn held(&self) -> rustc_hash::FxHashMap<&str, &Arc<str>> {
        let mut held = rustc_hash::FxHashMap::with_capacity_and_hasher(
            self.docs.values().map(BTreeSet::len).sum(),
            rustc_hash::FxBuildHasher,
        );
        held.extend(self.docs.values().flatten().map(|id| (&**id, id)));
        held
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn doc(&mut self, table: &str, id: &str) {
        if let Some(ids) = self.docs.get_mut(table) {
            if !ids.contains(id) {
                ids.insert(Arc::from(id));
            }
        } else {
            self.docs
                .insert(table.to_owned(), BTreeSet::from([Arc::from(id)]));
        }
    }

    pub(crate) fn scan(&mut self, table: &str, matching: Match, field: &str, value: ColValue) {
        self.points
            .push((table.to_owned(), field.to_owned(), value, matching));
    }

    pub(crate) fn range(
        &mut self,
        table: &str,
        index: &str,
        fields: Vec<String>,
        interval: Interval,
        matching: Match,
    ) {
        self.windows.push((
            table.to_owned(),
            index.to_owned(),
            fields,
            interval,
            matching,
        ));
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) const fn windows(&self) -> usize {
        self.windows.len()
    }

    pub(crate) fn read(&mut self, table: &str, field: &str) {
        self.disclosed
            .entry(table.to_owned())
            .or_default()
            .insert(field.to_owned());
    }

    pub(crate) fn unnamed(&mut self, ids: Vec<String>) {
        self.unnamed.extend(ids);
    }

    /// docs/spec/storage/ids.md, Unlanded
    pub(crate) fn paired(&mut self, id: &str) {
        self.paired.insert(id.to_owned());
    }

    pub(crate) fn read_point(&mut self, present: bool, id: Option<&str>) {
        if present {
            return;
        }
        match id {
            None => self.foreign = true,
            Some(id) => {
                self.misses.insert(id.to_owned());
            }
        }
    }

    pub(crate) fn read_range(&mut self, indexed: bool) {
        if !indexed {
            self.foreign = true;
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn wire(self) -> (ReadSet, Vec<Paged>, Vec<String>) {
        let mut whole = self.whole;
        let mut windows = Vec::with_capacity(self.windows.len());
        let mut wired = Vec::with_capacity(self.points.len());
        for (table, field, value, mut matching) in self.points {
            if matches!(value, ColValue::PendingCommitTs) {
                whole.insert(table);
                continue;
            }
            // docs/spec/runtime/dispatch.yaml, Readers
            matching.fields.drain(..matching.fields.len().min(1));
            matching.bounds.drain(..matching.bounds.len().min(1));
            wired.push((
                table,
                field,
                Valued::of(&value).probe().key(),
                wire_match(matching),
            ));
        }
        wired.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| match_order(&left.3, &right.3))
        });
        let mut shapes: Vec<(String, String, ReadMatch, Vec<Key>)> = Vec::new();
        for (table, field, value, matching) in wired {
            match shapes.last_mut() {
                Some((held, of, residual, values))
                    if *held == table
                        && *of == field
                        && match_order(residual, &matching).is_eq() =>
                {
                    values.push(value);
                }
                _ => shapes.push((table, field, matching, vec![value])),
            }
        }
        let points: Vec<ReadPoints> = shapes
            .into_iter()
            .map(|(table, field, matching, mut values)| {
                values.sort_unstable();
                values.dedup();
                ReadPoints {
                    table: Arc::from(table),
                    field: Arc::from(field),
                    r#match: Arc::new(matching),
                    values: values.into_boxed_slice(),
                }
            })
            .collect();
        for (table, index, fields, interval, matching) in self.windows {
            windows.push(ReadWindow {
                table,
                index,
                fields,
                lower: interval.lower.map(wire_end),
                upper: interval.upper.map(wire_end),
                r#match: wire_match(matching),
            });
        }
        let set = ReadSet {
            whole: whole.into_iter().collect(),
            docs: self
                .docs
                .into_iter()
                .map(|(table, ids)| (table, ids.into_iter().collect()))
                .collect(),
            disclosed: self
                .disclosed
                .into_iter()
                .map(|(table, fields)| ReadFields {
                    table,
                    fields: fields.into_iter().collect(),
                })
                .collect(),
            points,
            windows,
            unnamed: self.unnamed.into_iter().map(Arc::from).collect(),
            paired: self.paired.into_iter().map(Arc::from).collect(),
            shown: Vec::new(),
        };
        (set, self.pages, self.misses.into_iter().collect())
    }
}

fn wire_end(end: End) -> ReadEnd {
    ReadEnd {
        key: end.key.into_iter().map(Scalar::from).collect(),
        after: end.side == 1,
    }
}

fn wire_match(matching: Match) -> ReadMatch {
    ReadMatch {
        fields: matching.fields,
        bounds: matching
            .bounds
            .into_iter()
            .map(|bound| match bound {
                Bound::Eq { value } => binding::Bound::Eq {
                    value: Scalar::from(value),
                },
                Bound::Range {
                    lower,
                    lower_inclusive,
                    upper,
                    upper_inclusive,
                } => binding::Bound::Range {
                    lower: lower.map(Scalar::from),
                    lower_inclusive,
                    upper: upper.map(Scalar::from),
                    upper_inclusive,
                },
            })
            .collect(),
    }
}
