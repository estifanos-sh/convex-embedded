//! What one active container renders, read off its folded state as a projection consumes it.

use crate::protocol::CanonicalValue;
use crate::OperationId;

/// One active container's rendered state.
#[derive(Clone, Debug, PartialEq)]
pub enum Observed {
    /// The cell's winning value, `None` while nothing is assigned.
    Cell(Option<CanonicalValue>),
    /// The exact sum.
    Count(crate::integer::Integer),
    Set(Vec<CanonicalValue>),
    /// Each live key and its winning value, in key order.
    Map(Vec<(String, CanonicalValue)>),
    /// Each rendered element: its insert and value, in order.
    Sequence(Vec<(OperationId, CanonicalValue)>),
    Text(ObservedText),
    Tree(ObservedTree),
}

/// A text's visible characters and the marks over them, as runs.
#[derive(Clone, Debug, PartialEq)]
pub struct ObservedText {
    pub text: String,
    pub marks: Vec<ObservedMark>,
}

/// One key holding one value on the visible scalars ranked `from` up to `to`, consecutively.
#[derive(Clone, Debug, PartialEq)]
pub struct ObservedMark {
    pub from: usize,
    pub to: usize,
    pub key: String,
    pub value: CanonicalValue,
}

/// A tree's rendered nodes, flat and in pre-order: each names its children by index, so a deep
/// tree drops and walks without recursion.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObservedTree {
    pub nodes: Vec<ObservedNode>,
    pub roots: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObservedNode {
    pub id: OperationId,
    pub value: CanonicalValue,
    pub children: Vec<usize>,
}
