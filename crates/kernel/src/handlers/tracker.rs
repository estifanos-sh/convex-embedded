//! What one evaluation of a query read, as the watches match commits against it: a table read
//! wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan or a
//! page reruns when a written row's after image falls inside its bounds or window.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::Scalar;
use storage::{Bound, ColValue};

use super::meter::{End, Interval};

/// What a watched query's run read, in the terms a commit's rows are matched against: a table read
/// whole, the rows read by id, the collaborative fields disclosed, the scans with a leading
/// equality, the windows of index keys a page or range read covered, and the ids it could not
/// place, in order: a minted id no lineage pair names (docs/spec/storage/ids.md, Unnamed), or a
/// hosted id of a table number the store has not learned (docs/spec/storage/ids.md, Unlanded).
#[derive(Clone, PartialEq)]
pub(crate) struct ReadSet {
    pub(crate) whole: Vec<String>,
    pub(crate) docs: Vec<ReadDocs>,
    pub(crate) disclosed: Vec<ReadFields>,
    pub(crate) points: Vec<ReadPoint>,
    pub(crate) windows: Vec<ReadWindow>,
    pub(crate) unnamed: Vec<Arc<str>>,
    pub(crate) shown: Vec<ReadShown>,
}

impl ReadSet {
    pub(crate) const fn empty() -> Self {
        Self {
            whole: Vec::new(),
            docs: Vec::new(),
            disclosed: Vec::new(),
            points: Vec::new(),
            windows: Vec::new(),
            unnamed: Vec::new(),
            shown: Vec::new(),
        }
    }

    /// Whether it reads any of `tables`, by id, by point or by range.
    pub(crate) fn reaches(&self, tables: &BTreeSet<String>) -> bool {
        self.whole.iter().any(|table| tables.contains(table))
            || self.docs.iter().any(|read| tables.contains(&read.table))
            || self.points.iter().any(|read| tables.contains(&read.table))
            || self.windows.iter().any(|read| tables.contains(&read.table))
    }

    pub(crate) fn join(&mut self, copied: Copied) {
        let mut tables: BTreeMap<String, Vec<Arc<str>>> = BTreeMap::new();
        for ((table, id), fields) in copied.rows {
            tables
                .entry(table.clone())
                .or_default()
                .push(Arc::clone(&id));
            if !fields.is_empty() {
                self.shown.push(ReadShown {
                    table,
                    id,
                    fields: fields.into_iter().collect(),
                });
            }
        }
        for (table, ids) in tables {
            match self
                .docs
                .binary_search_by(|read| read.table.as_str().cmp(&table))
            {
                Ok(at) => {
                    if let Some(read) = self.docs.get_mut(at) {
                        read.ids.extend(ids);
                        read.ids.sort_unstable();
                        read.ids.dedup();
                    }
                }
                Err(at) => self.docs.insert(at, ReadDocs { table, ids }),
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

/// An end of a window: it stands `after` every key extending its prefix, or before them all.
#[derive(Clone, PartialEq)]
pub(crate) struct ReadEnd {
    pub(crate) key: Vec<Scalar>,
    pub(crate) after: bool,
}

/// The bounds a row must meet on the index fields to hit a read.
#[derive(Clone, PartialEq)]
pub(crate) struct ReadMatch {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<binding::Bound>,
}

/// The rows read by id, in order: the watches' readers index holds the same ids.
#[derive(Clone, PartialEq)]
pub(crate) struct ReadDocs {
    pub(crate) table: String,
    pub(crate) ids: Vec<Arc<str>>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct ReadFields {
    pub(crate) table: String,
    pub(crate) fields: Vec<String>,
}

/// A scan's leading equality. A read set holds its points in [`ReadPoint::order`], each once, so
/// a rerun's points merge-walk against the last run's.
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

/// A paginated read of an evaluation: the read it is, how it answered, and the order it walks.
#[derive(Clone)]
pub(crate) struct Paged {
    /// The read's range and start cursor, which a watch pins its end under.
    pub(crate) key: String,
    pub(crate) continue_cursor: String,
    pub(crate) is_done: bool,
    /// Whether it read to a fixed end: the caller's `endCursor`, or the one its watch pinned.
    pub(crate) pinned: bool,
    pub(crate) fields: Vec<String>,
    /// The values the read's leading fields equal, which a deployment's cursor leaves out.
    pub(crate) equal: Vec<ColValue>,
    pub(crate) scope: String,
    /// The window of the read set its rows were read over, and whether it walks descending.
    pub(crate) window: Option<(usize, bool)>,
}

/// What a read must meet to hit a scan: the bounds on the leading fields of the index it read.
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
    docs: BTreeMap<String, BTreeSet<Arc<str>>>,
    points: Vec<(String, String, ColValue, Match)>,
    windows: Vec<(String, String, Vec<String>, Interval, Match)>,
    disclosed: BTreeMap<String, BTreeSet<String>>,
    unnamed: BTreeSet<String>,
    pub(crate) pages: Vec<Paged>,
    pub(crate) waiting: bool,
    /// Whether the evaluation read what the local store could not answer by itself.
    pub(crate) foreign: bool,
    pub(crate) unreturned: bool,
    /// Whether the evaluation served a sealed file's URL opened, or was refused it, which only the
    /// device's run answers (docs/spec/fields/sealed.yaml, Served).
    pub(crate) opened: bool,
    pub(crate) misses: BTreeSet<String>,
}

impl Tracker {
    pub(crate) fn table(&mut self, table: &str) {
        self.whole.insert(table.to_owned());
    }

    /// The rows read by id, by table, taken: a mutation's commit names them to its frame.
    pub(crate) fn rows(&mut self) -> BTreeMap<String, BTreeSet<Arc<str>>> {
        std::mem::take(&mut self.docs)
    }

    /// A row read by id, its id held once however often it is read.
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

    /// The next window's place in the read set.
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

    /// What the core matches commits against, its pages and the ids it missed, moved out of the
    /// evaluation: a read it cannot name by index keys (an endpoint no column holds) reads its
    /// table whole.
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
            docs: self
                .docs
                .into_iter()
                .map(|(table, ids)| ReadDocs {
                    table,
                    ids: ids.into_iter().collect(),
                })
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
