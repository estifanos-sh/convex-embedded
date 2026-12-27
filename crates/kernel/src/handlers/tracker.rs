//! docs/spec/runtime/dispatch.yaml, Tracked

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use storage::{Bound, ColValue};

use super::meter::Interval;

/// docs/spec/storage/ids.md, Unnamed, Unlanded
#[derive(Clone, PartialEq)]
pub(crate) struct ReadSet {
    pub(crate) whole: Vec<String>,
    pub(crate) docs: Ids,
    pub(crate) disclosed: Vec<ReadFields>,
    pub(crate) points: Vec<ReadPoints>,
    pub(crate) windows: Vec<Arc<ReadWindow>>,
    pub(crate) unnamed: Vec<Arc<str>>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) paired: Vec<Arc<str>>,
}

fn each<'a, Ids>(docs: &'a BTreeMap<String, Ids>) -> impl Iterator<Item = (&'a str, &'a str)>
where
    &'a Ids: IntoIterator<Item = &'a Arc<str>>,
{
    docs.iter()
        .flat_map(|(table, ids)| ids.into_iter().map(move |id| (table.as_str(), &**id)))
}

impl ReadSet {
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&str, &str)> {
        each(&self.docs)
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
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn keep(&mut self, last: &Self) {
        for (window, was) in self.windows.iter_mut().zip(&last.windows) {
            if window == was {
                *window = Arc::clone(was);
            }
        }
        for point in &mut self.points {
            if let Ok(at) = last.points.binary_search_by(|was| was.order(point))
                && let Some(was) = last.points.get(at)
            {
                point.r#match = Arc::clone(&was.r#match);
            }
        }
    }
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
    pub(crate) r#match: Arc<Match>,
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

pub(crate) fn match_order(left: &Match, right: &Match) -> Ordering {
    left.fields.cmp(&right.fields).then_with(|| {
        left.bounds
            .iter()
            .zip(&right.bounds)
            .map(|(left, right)| bound_order(left, right))
            .find(|order| order.is_ne())
            .unwrap_or_else(|| left.bounds.len().cmp(&right.bounds.len()))
    })
}

fn limit_order(left: Option<&ColValue>, right: Option<&ColValue>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.compare(right),
        _ => left.is_some().cmp(&right.is_some()),
    }
}

fn bound_order(left: &Bound, right: &Bound) -> Ordering {
    use Bound::{Eq, Range};
    match (left, right) {
        (Eq { value: left }, Eq { value: right }) => left.compare(right),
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
    pub(crate) range: Interval,
    pub(crate) r#match: Match,
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone)]
pub(crate) struct Match {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
}

impl PartialEq for Match {
    fn eq(&self, other: &Self) -> bool {
        match_order(self, other).is_eq()
    }
}

impl Eq for Match {}

impl PartialOrd for Match {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Match {
    fn cmp(&self, other: &Self) -> Ordering {
        match_order(self, other)
    }
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact one run reports, not a state"
)]
pub(crate) struct Tracker {
    whole: BTreeSet<String>,
    docs: Docs,
    /// docs/spec/runtime/dispatch.yaml, Readers
    points: BTreeMap<(String, String, Match), BTreeSet<Key>>,
    windows: Vec<ReadWindow>,
    disclosed: BTreeMap<String, BTreeSet<String>>,
    unnamed: BTreeSet<String>,
    paired: BTreeSet<String>,
    pub(crate) waiting: bool,
    pub(crate) unreturned: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unmatched: bool,
    /// docs/spec/files/reads.yaml, Uninstalled
    pub(crate) unfiled: bool,
    pub(crate) misses: BTreeSet<String>,
    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) unvouched: bool,
}

impl Tracker {
    pub(crate) fn table(&mut self, table: &str) {
        self.whole.insert(table.to_owned());
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) fn seen(&self) -> Vec<(&str, &str)> {
        each(&self.docs).collect()
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn rows(&mut self) -> Docs {
        std::mem::take(&mut self.docs)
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

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(crate) fn scan(&mut self, table: &str, mut matching: Match, field: &str, value: &ColValue) {
        if matches!(value, ColValue::PendingCommitTs) {
            self.table(table);
            return;
        }
        matching.fields.drain(..matching.fields.len().min(1));
        matching.bounds.drain(..matching.bounds.len().min(1));
        self.points
            .entry((table.to_owned(), field.to_owned(), matching))
            .or_default()
            .insert(Valued::of(value).probe().key());
    }

    pub(crate) fn range(&mut self, window: ReadWindow) {
        self.windows.push(window);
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

    pub(crate) fn read_point(&mut self, present: bool, id: &str) {
        if !present {
            self.misses.insert(id.to_owned());
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Tracked
    pub(crate) fn wire(self) -> (ReadSet, Vec<String>) {
        let points = self
            .points
            .into_iter()
            .map(|((table, field, matching), values)| ReadPoints {
                table: Arc::from(table),
                field: Arc::from(field),
                r#match: Arc::new(matching),
                values: values.into_iter().collect(),
            })
            .collect();
        let set = ReadSet {
            whole: self.whole.into_iter().collect(),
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
            windows: self.windows.into_iter().map(Arc::new).collect(),
            unnamed: self.unnamed.into_iter().map(Arc::from).collect(),
            paired: self.paired.into_iter().map(Arc::from).collect(),
        };
        (set, self.misses.into_iter().collect())
    }
}
