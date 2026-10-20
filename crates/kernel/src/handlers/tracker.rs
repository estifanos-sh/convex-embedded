//! What one evaluation of a query read, as the watches match commits against it: a table read
//! wholesale reruns on any row of it; a point read reruns on that row; an index-bounded scan or a
//! page reruns when a written row's after image falls inside its bounds or window.

use std::collections::{BTreeMap, BTreeSet};

use binding::Scalar;
use storage::{Bound, ColValue};

use super::meter::{End, Interval};

/// What a watched query's run read, in the terms a commit's rows are matched against: a table read
/// whole, the rows read by id, the collaborative fields disclosed, the scans with a leading
/// equality and the windows of index keys a page or range read covered.
#[derive(Clone, PartialEq)]
pub(crate) struct ReadSet {
    pub(crate) whole: Vec<String>,
    pub(crate) docs: Vec<ReadDocs>,
    pub(crate) disclosed: Vec<ReadFields>,
    pub(crate) points: Vec<ReadPoint>,
    pub(crate) windows: Vec<ReadWindow>,
}

impl ReadSet {
    pub(crate) const fn empty() -> Self {
        Self {
            whole: Vec::new(),
            docs: Vec::new(),
            disclosed: Vec::new(),
            points: Vec::new(),
            windows: Vec::new(),
        }
    }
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

#[derive(Clone, PartialEq)]
pub(crate) struct ReadDocs {
    pub(crate) table: String,
    pub(crate) ids: Vec<String>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct ReadFields {
    pub(crate) table: String,
    pub(crate) fields: Vec<String>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct ReadPoint {
    pub(crate) table: String,
    pub(crate) field: String,
    pub(crate) value: Scalar,
    pub(crate) r#match: ReadMatch,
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
    pub(crate) scope: String,
}

/// What a read must meet to hit a scan: the bounds on the leading fields of the index it read.
#[derive(Clone)]
pub(crate) struct Match {
    pub(crate) fields: Vec<String>,
    pub(crate) bounds: Vec<Bound>,
}

#[derive(Default)]
pub(crate) struct Tracker {
    whole: BTreeSet<String>,
    docs: BTreeMap<String, BTreeSet<String>>,
    points: Vec<(String, String, ColValue, Match)>,
    windows: Vec<(String, String, Vec<String>, Interval, Match)>,
    disclosed: BTreeMap<String, BTreeSet<String>>,
    pub(crate) pages: Vec<Paged>,
    pub(crate) waiting: bool,
    /// Whether the evaluation read what the local store could not answer by itself.
    pub(crate) foreign: bool,
    pub(crate) misses: BTreeSet<String>,
}

impl Tracker {
    pub(crate) fn table(&mut self, table: &str) {
        self.whole.insert(table.to_owned());
    }

    pub(crate) fn doc(&mut self, table: &str, id: String) {
        if let Some(ids) = self.docs.get_mut(table) {
            ids.insert(id);
        } else {
            self.docs.insert(table.to_owned(), BTreeSet::from([id]));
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

    pub(crate) fn read(&mut self, table: &str, field: &str) {
        self.disclosed
            .entry(table.to_owned())
            .or_default()
            .insert(field.to_owned());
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

    /// What the core matches commits against: a read it cannot name by index keys (an endpoint no
    /// column holds) reads its table whole.
    pub(crate) fn wire(&self) -> ReadSet {
        let mut whole = self.whole.clone();
        let mut points = Vec::new();
        let mut windows = Vec::new();
        for (table, field, value, matching) in &self.points {
            if matches!(value, ColValue::PendingCommitTs) {
                whole.insert(table.clone());
            } else {
                points.push(ReadPoint {
                    table: table.clone(),
                    field: field.clone(),
                    value: Scalar::from(value.clone()),
                    r#match: wire_match(matching),
                });
            }
        }
        for (table, index, fields, interval, matching) in &self.windows {
            windows.push(ReadWindow {
                table: table.clone(),
                index: index.clone(),
                fields: fields.clone(),
                lower: interval.lower.as_ref().map(wire_end),
                upper: interval.upper.as_ref().map(wire_end),
                r#match: wire_match(matching),
            });
        }
        ReadSet {
            whole: whole.into_iter().collect(),
            docs: self
                .docs
                .iter()
                .map(|(table, ids)| ReadDocs {
                    table: table.clone(),
                    ids: ids.iter().cloned().collect(),
                })
                .collect(),
            disclosed: self
                .disclosed
                .iter()
                .map(|(table, fields)| ReadFields {
                    table: table.clone(),
                    fields: fields.iter().cloned().collect(),
                })
                .collect(),
            points,
            windows,
        }
    }
}

fn wire_end(end: &End) -> ReadEnd {
    ReadEnd {
        key: end.key.iter().cloned().map(Scalar::from).collect(),
        after: end.side == 1,
    }
}

fn wire_match(matching: &Match) -> ReadMatch {
    ReadMatch {
        fields: matching.fields.clone(),
        bounds: matching
            .bounds
            .iter()
            .map(|bound| match bound {
                Bound::Eq { value } => binding::Bound::Eq {
                    value: Scalar::from(value.clone()),
                },
                Bound::Range {
                    lower,
                    lower_inclusive,
                    upper,
                    upper_inclusive,
                } => binding::Bound::Range {
                    lower: lower.clone().map(Scalar::from),
                    lower_inclusive: *lower_inclusive,
                    upper: upper.clone().map(Scalar::from),
                    upper_inclusive: *upper_inclusive,
                },
            })
            .collect(),
    }
}
