use crate::query::Expression;

use super::{Bound, ColValue, Order, Page};

/// One execution of a query's plan: an index range in an order, its filters, and how much of it
/// to read. The executor walks the range past `after`, laying the open run's staged rows over the
/// store's for a read of its handler (`run`), counts each row as the index yields it, before any
/// filter, and hands on only the rows every filter passes.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    /// Resume strictly past this key, one value per physical order column.
    pub after: Option<Vec<ColValue>>,
    /// The collaborative fields the run builds; every other one stays out of the rows.
    pub merge: Option<Vec<String>>,
    pub filters: Vec<Expression>,
    /// The collaborative field paths the table declares, which a filter reading one discloses.
    pub declared: Vec<String>,
    /// For a read of the open run's handler, the field paths the read orders its rows by: the
    /// index's fields, then `_creationTime` and `_id`, the bounds over the first of them. The rows
    /// the run staged of the table are laid over the store's in that order, each standing in for
    /// the stored row of its id, and a row it deleted is gone.
    pub run: Option<Vec<String>>,
    /// The most rows to hand on.
    pub take: usize,
    /// A page's read limits, `None` for a read without them.
    pub page: Option<PageLimits>,
    /// The key a pinned page ends at: the walk stops before the first row past it.
    pub end: Option<Vec<ColValue>>,
    /// What the transaction may still read: the walk stops at the row that crosses it.
    pub budget: Budget,
    /// The length of the hosted ids the table's rows hold, which a document is measured with.
    pub hosted: usize,
}

/// A row the open run staged that a read handed on: its id, creation time, fields, and its key
/// in the read's order.
#[derive(Debug, Clone)]
pub struct StagedRow {
    pub id: String,
    pub creation_time: f64,
    pub fields: value::Object,
    pub key: Vec<ColValue>,
}

/// `maximumRowsRead` and `maximumBytesRead`, and whether the page is pinned at its end, which
/// reads its whole range.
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

/// What one execution read and hands on.
#[derive(Debug, Clone, Default)]
pub struct PlanAnswer {
    /// The store's rows every filter passed, in order.
    pub page: Page,
    /// The order rows are handed on in: `0` the page's next row, `k + 1` the `k`th staged row.
    pub order: Vec<u32>,
    /// The staged rows the walk handed on, which `order` names.
    pub staged: Vec<StagedRow>,
    /// The rows the walk read, before any filter, and their bytes as the deployment holds them.
    pub read: usize,
    pub bytes: usize,
    /// The bytes of the rows read as the device holds them, which a page's limits count.
    pub scanned: usize,
    /// Where the store's walk stands, which the next execution resumes past.
    pub after: Option<Vec<ColValue>>,
    /// Whether the walk ran out of range.
    pub exhausted: bool,
    /// Whether a page limit ended the walk.
    pub cut: bool,
    /// The key of the last row read, and of the row a page splits after.
    pub last: Option<Vec<ColValue>>,
    pub middle: Option<Vec<ColValue>>,
    /// The collaborative fields a filter read.
    pub disclosed: Vec<String>,
}
