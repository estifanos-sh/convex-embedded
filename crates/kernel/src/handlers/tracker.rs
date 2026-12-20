//! docs/spec/runtime/dispatch.yaml, Tracked

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::Scalar;
use storage::{Bound, ColValue};

use super::meter::{End, Interval};

/// docs/spec/storage/ids.md, Unnamed, Unlanded
#[derive(Clone, PartialEq)]
pub(crate) struct ReadSet {
    pub(crate) whole: Vec<String>,
    pub(crate) docs: Docs,
    pub(crate) disclosed: Vec<ReadFields>,
    pub(crate) points: Vec<ReadPoint>,
    pub(crate) windows: Vec<ReadWindow>,
    pub(crate) unnamed: Vec<Arc<str>>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) paired: Vec<Arc<str>>,
    pub(crate) shown: Vec<ReadShown>,
}

impl ReadSet {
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
            || self.points.iter().any(|read| tables.contains(&read.table))
            || self.windows.iter().any(|read| tables.contains(&read.table))
    }

    pub(crate) fn join(&mut self, copied: Copied) {
        for ((table, id), fields) in copied.rows {
            if let Some(ids) = self.docs.get_mut(&table) {
                ids.insert(Arc::clone(&id));
            } else {
                self.docs
                    .insert(table.clone(), BTreeSet::from([Arc::clone(&id)]));
            }
            if !fields.is_empty() {
                self.shown.push(ReadShown {
                    table,
                    id,
                    fields: fields.into_iter().collect(),
                });
            }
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

#[derive(Clone, PartialEq)]
pub(crate) struct ReadShown {
    pub(crate) table: String,
    pub(crate) id: Arc<str>,
    pub(crate) fields: Vec<String>,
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

#[derive(Clone, PartialEq)]
pub(crate) struct ReadFields {
    pub(crate) table: String,
    pub(crate) fields: Vec<String>,
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone, PartialEq)]
pub(crate) struct ReadPoint {
    pub(crate) table: String,
    pub(crate) field: String,
    pub(crate) value: Scalar,
    pub(crate) r#match: ReadMatch,
}

impl ReadPoint {
    pub(crate) fn order(&self, other: &Self) -> Ordering {
        self.table
            .cmp(&other.table)
            .then_with(|| self.field.cmp(&other.field))
            .then_with(|| scalar_order(&self.value, &other.value))
            .then_with(|| self.r#match.fields.cmp(&other.r#match.fields))
            .then_with(|| {
                let (left, right) = (&self.r#match.bounds, &other.r#match.bounds);
                left.iter()
                    .zip(right)
                    .map(|(left, right)| bound_order(left, right))
                    .find(|order| order.is_ne())
                    .unwrap_or_else(|| left.len().cmp(&right.len()))
            })
    }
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
}

/// docs/spec/runtime/dispatch.yaml, Tracked
#[derive(Clone)]
pub(crate) struct Match {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact one evaluation reports, not a state"
)]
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
    /// docs/spec/runtime/dispatch.yaml, Tracked; docs/spec/fields/sealed.yaml, Served
    pub(crate) opened: bool,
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
        let mut points = Vec::with_capacity(self.points.len());
        let mut windows = Vec::with_capacity(self.windows.len());
        for (table, field, value, matching) in self.points {
            if matches!(value, ColValue::PendingCommitTs) {
                whole.insert(table);
            } else {
                points.push(ReadPoint {
                    table,
                    field,
                    value: Scalar::from(value),
                    r#match: wire_match(matching),
                });
            }
        }
        points.sort_by(ReadPoint::order);
        points.dedup_by(|left, right| left.order(right).is_eq());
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
            docs: self.docs,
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
