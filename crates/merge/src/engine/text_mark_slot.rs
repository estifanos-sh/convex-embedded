//! One text-mark slot: a scalar and key, derived from the mark index when read and never kept.
//!
//! The slot's marks run by descending priority. An author saw only marks below it in priority,
//! and what an author saw is closed under causality, so the maximal marks are those no higher
//! maximal one saw, and the highest mark, which the rendering picks, is always maximal.

use super::{contributions::saw, text_mark_index::MarkEntry, Disposition, OpRef, Priority};

pub(super) struct MarkSlot<'a> {
    held: Vec<&'a MarkEntry>,
    maximal: Vec<&'a MarkEntry>,
}

impl<'a> MarkSlot<'a> {
    pub(super) fn new(held: Vec<&'a MarkEntry>) -> Self {
        let mut maximal: Vec<&MarkEntry> = Vec::new();
        for mark in &held {
            if !maximal.iter().any(|above| saw(&above.op, &mark.op)) {
                maximal.push(mark);
            }
        }
        Self { held, maximal }
    }

    fn at(&self, op: &OpRef) -> Option<usize> {
        let priority = op.priority();
        self.held
            .binary_search_by(|mark| priority.cmp(&mark.op.priority()))
            .ok()
    }

    fn maximal(&self, priority: &Priority) -> bool {
        self.maximal
            .iter()
            .any(|mark| mark.op.priority() == *priority)
    }

    /// How `op` stands on this scalar, or `None` when the slot holds no such mark.
    pub(super) fn disposition(&self, op: &OpRef) -> Option<Disposition> {
        Some(match self.at(op)? {
            0 => Disposition::Current,
            _ if self.maximal(&op.priority()) => Disposition::Concurrent,
            _ => Disposition::Replaced,
        })
    }

    /// How many marks the listing holds, and the `limit` of them from `offset`.
    pub(super) fn page(&self, maximal: bool, offset: usize, limit: usize) -> (usize, Vec<OpRef>) {
        let order = if maximal { &self.maximal } else { &self.held };
        let page = order
            .iter()
            .skip(offset)
            .take(limit)
            .map(|mark| mark.op.clone())
            .collect();
        (order.len(), page)
    }

    /// The marks that directly replaced `op` on this scalar: each saw it, and saw no other mark of
    /// the slot that saw it. How many, and the `limit` from `offset`, by descending priority.
    pub(super) fn replacers(&self, op: &OpRef, offset: usize, limit: usize) -> (usize, Vec<OpRef>) {
        let Some(at) = self.at(op) else {
            return (0, Vec::new());
        };
        let seers: Vec<&MarkEntry> = self.held[..at]
            .iter()
            .copied()
            .filter(|mark| saw(&mark.op, op))
            .collect();
        let direct: Vec<&MarkEntry> = seers
            .iter()
            .copied()
            .filter(|mark| {
                !seers.iter().any(|other| {
                    other.op.priority() != mark.op.priority() && saw(&mark.op, &other.op)
                })
            })
            .collect();
        let page = direct
            .iter()
            .skip(offset)
            .take(limit)
            .map(|mark| mark.op.clone())
            .collect();
        (direct.len(), page)
    }
}
