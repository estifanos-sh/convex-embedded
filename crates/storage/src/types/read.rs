//! docs/spec/storage/layout.md, Documents

use std::cmp::Ordering;

use super::ColValue;

/// docs/spec/storage/layout.md, Objects
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub shape: u32,
    pub rows: value::Parts,
    pub next: Option<Vec<ColValue>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    Eq {
        value: ColValue,
    },
    Range {
        lower: Option<ColValue>,
        lower_inclusive: bool,
        upper: Option<ColValue>,
        upper_inclusive: bool,
    },
}

/// docs/spec/runtime/dispatch.yaml, Ends
pub type Edge = Option<(ColValue, bool)>;

/// docs/spec/runtime/dispatch.yaml, Streamed
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Range {
    pub equal: Vec<ColValue>,
    pub lower: Edge,
    pub upper: Edge,
}

impl Range {
    #[must_use]
    pub fn decode(bounds: &[Bound]) -> Option<Self> {
        let mut range = Self::default();
        let mut bounds = bounds.iter();
        for bound in bounds.by_ref() {
            match bound {
                Bound::Eq { value } => range.equal.push(value.clone()),
                Bound::Range {
                    lower,
                    lower_inclusive,
                    upper,
                    upper_inclusive,
                } => {
                    range.lower = lower.clone().map(|key| (key, *lower_inclusive));
                    range.upper = upper.clone().map(|key| (key, *upper_inclusive));
                    break;
                }
            }
        }
        bounds.next().is_none().then_some(range)
    }

    #[must_use]
    pub const fn ranged(&self) -> bool {
        self.lower.is_some() || self.upper.is_some()
    }

    #[must_use]
    pub fn columns(&self) -> usize {
        self.equal.len() + usize::from(self.ranged())
    }

    #[must_use]
    pub fn holds(&self, column: usize, held: &ColValue) -> bool {
        match self.equal.get(column) {
            Some(value) => held.compare(value) == Ordering::Equal,
            None => [
                (&self.lower, Ordering::Greater),
                (&self.upper, Ordering::Less),
            ]
            .into_iter()
            .all(|(edge, within)| {
                edge.as_ref().is_none_or(|(end, inclusive)| {
                    let order = held.compare(end);
                    order == within || (*inclusive && order == Ordering::Equal)
                })
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Asc,
    Desc,
}

/// docs/spec/queries/pagination.yaml, Resumed
#[derive(Debug, Clone, Default)]
pub struct ReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    pub page_size: Option<usize>,
    pub resume_after_key: Option<Vec<ColValue>>,
}

/// docs/spec/search/consistency.yaml, Staged
#[derive(Debug, Clone, Default)]
pub struct SearchSpec<'a> {
    pub table: String,
    pub index: String,
    pub query: String,
    pub filters: Vec<String>,
    pub filter_values: Option<&'a [u8]>,
    /// docs/spec/search/consistency.yaml, Staged
    pub staged: Vec<SearchRow<'a>>,
    pub deleted: Vec<String>,
    /// docs/spec/search/rank.yaml, Cursor
    pub after: Option<SearchHit>,
    /// docs/spec/search/rank.yaml, Cursor; docs/spec/queries/pagination.yaml, Pass
    pub until: Option<SearchHit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub id: String,
    pub score: f32,
    pub creation_time: f64,
}

#[derive(Debug, Clone)]
pub struct SearchRow<'a> {
    pub id: String,
    pub creation_time: f64,
    pub fields: &'a [u8],
}

/// docs/spec/search/vector.yaml, Surface
#[derive(Debug, Clone, Default)]
pub struct VectorSpec {
    pub table: String,
    pub index: String,
    pub vector: Vec<f32>,
    pub limit: usize,
    /// docs/spec/search/vector.yaml, Filter
    pub filter: Vec<(String, Option<Vec<u8>>)>,
}

/// docs/spec/search/vector.yaml, Surface
#[derive(Debug, Clone, PartialEq)]
pub struct VectorHit {
    pub id: String,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct SearchRanked {
    pub hits: Vec<SearchHit>,
    pub capped: bool,
    pub rows: crate::objects::Objects,
}
