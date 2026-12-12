use crate::query::Expression;

use super::{Bound, ColValue, Order};
use crate::objects::Objects;

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    pub after: Option<Vec<ColValue>>,
    pub filters: Vec<Expression>,
    pub declared: Vec<String>,
    pub run: Option<Vec<String>>,
    pub take: usize,
    pub page: Option<PageLimits>,
    pub end: Option<Vec<ColValue>>,
    pub budget: Budget,
    pub hosted: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PageLimits {
    pub rows: Option<usize>,
    pub bytes: Option<usize>,
    pub pinned: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub rows: usize,
    pub bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            rows: usize::MAX,
            bytes: usize::MAX,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlanAnswer {
    pub rows: Objects,
    pub read: usize,
    pub bytes: usize,
    pub scanned: usize,
    pub after: Option<Vec<ColValue>>,
    pub exhausted: bool,
    pub cut: bool,
    pub last: Option<Vec<ColValue>>,
    pub middle: Option<Vec<ColValue>>,
    pub disclosed: Vec<String>,
    /// docs/spec/storage/ids.md, Unnamed
    pub unnamed: Vec<String>,
}
