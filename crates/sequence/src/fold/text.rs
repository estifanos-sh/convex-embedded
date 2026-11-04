use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Object, Value};

use crate::id::Id;
use crate::values::Values;

use super::positions::{Positions, ROOT};
use super::row::Side;
use super::rows::{Rows, Seen, NONE};
use super::Work;

struct Mark {
    key: Arc<str>,
    row: u32,
    index: u32,
    value: Option<Value>,
}

/// docs/spec/fields/conflicts.yaml, Marks
pub(super) struct Text {
    pub(super) pos: Positions,
    scalars: Vec<char>,
    deleters: FxHashMap<u32, Vec<u32>>,
    marks: FxHashMap<u32, Vec<Mark>>,
}

impl Text {
    pub(super) fn new() -> Self {
        Self {
            pos: Positions::new(),
            scalars: vec!['\0'],
            deleters: FxHashMap::default(),
            marks: FxHashMap::default(),
        }
    }

    fn deleted(&self, rows: &Rows, seen: &Seen, node: u32) -> bool {
        self.deleters
            .get(&node)
            .is_some_and(|rows_by| rows_by.iter().any(|row| seen.knows(rows, *row)))
    }

    fn visible(&self, rows: &Rows, seen: &Seen, node: u32) -> bool {
        seen.knows(rows, self.pos.nodes[node as usize].row) && !self.deleted(rows, seen, node)
    }

    pub(super) fn holds(&self, id: &Id) -> bool {
        self.pos.find(id).is_some()
    }

    pub(super) fn insert(
        &mut self,
        parent: Option<&Id>,
        side: Side,
        first: &Id,
        text: &str,
        row: u32,
        work: &mut Work,
    ) {
        let (mut at, mut side) = (
            parent.and_then(|id| self.pos.find(id)).unwrap_or(ROOT),
            side,
        );
        for (offset, scalar) in (0u32..).zip(text.chars()) {
            at = self.pos.insert(at, side, first.add(offset), row, work);
            side = Side::Right;
            if self.scalars.len() <= at as usize {
                self.scalars.resize(at as usize + 1, '\0');
            }
            self.scalars[at as usize] = scalar;
        }
    }

    pub(super) fn uninsert(&mut self, first: &Id, len: u32) -> bool {
        for offset in (0..len).rev() {
            let Some(node) = self.pos.find(&first.add(offset)) else {
                continue;
            };
            if !self.pos.leaf(node) {
                return false;
            }
            self.pos.unlink(node);
            self.deleters.remove(&node);
            self.marks.remove(&node);
            self.scalars.truncate(self.pos.nodes.len());
        }
        true
    }

    fn range(&self, first: &Id, last: &Id, work: &mut Work) -> Vec<u32> {
        let (Some(from), Some(to)) = (self.pos.find(first), self.pos.find(last)) else {
            return Vec::new();
        };
        let mut nodes = Vec::new();
        self.pos.range(from, to, work, &mut |node| nodes.push(node));
        nodes
    }

    pub(super) fn delete(
        &mut self,
        rows: &Rows,
        seen: &Seen,
        (first, last): (&Id, &Id),
        row: u32,
        work: &mut Work,
    ) {
        for node in self.range(first, last, work) {
            if seen.knows(rows, self.pos.nodes[node as usize].row) {
                self.deleters.entry(node).or_default().push(row);
            }
        }
    }

    pub(super) fn undelete(&mut self, (first, last): (&Id, &Id), row: u32, work: &mut Work) {
        for node in self.range(first, last, work) {
            if let Some(held) = self.deleters.get_mut(&node) {
                held.retain(|by| *by != row);
                if held.is_empty() {
                    self.deleters.remove(&node);
                }
            }
        }
    }

    pub(super) fn mark(
        &mut self,
        rows: &Rows,
        seen: &Seen,
        (first, last): (&Id, &Id),
        (key, value): (&str, Option<&Value>),
        (row, index): (u32, u32),
        work: &mut Work,
    ) {
        let key: Arc<str> = Arc::from(key);
        for node in self.range(first, last, work) {
            if self.visible(rows, seen, node) {
                self.marks.entry(node).or_default().push(Mark {
                    key: Arc::clone(&key),
                    row,
                    index,
                    value: value.cloned(),
                });
            }
        }
    }

    pub(super) fn unmark(
        &mut self,
        (first, last): (&Id, &Id),
        (row, index): (u32, u32),
        work: &mut Work,
    ) {
        for node in self.range(first, last, work) {
            if let Some(held) = self.marks.get_mut(&node) {
                held.retain(|mark| mark.row != row || mark.index != index);
                if held.is_empty() {
                    self.marks.remove(&node);
                }
            }
        }
    }

    pub(super) fn at(&self, rows: &Rows, seen: &Seen, rank: u64, work: &mut Work) -> Option<u32> {
        let (mut at, mut seen_rank) = (self.pos.after(ROOT, work), 0);
        while at != NONE {
            if self.visible(rows, seen, at) {
                if seen_rank == rank {
                    return Some(at);
                }
                seen_rank += 1;
            }
            at = self.pos.after(at, work);
        }
        None
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        rows: &Rows,
        seen: &Seen,
        rank: u64,
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let left = match rank {
            0 => ROOT,
            _ => self.at(rows, seen, rank - 1, work)?,
        };
        let present = |node: u32| seen.knows(rows, self.pos.nodes[node as usize].row);
        let (left, right, side) = self.pos.origin(left, &present, work);
        let id =
            |node: u32| (node != ROOT && node != NONE).then(|| self.pos.nodes[node as usize].id);
        Some((id(left), id(right), side))
    }

    pub(super) fn id(&self, node: u32) -> Id {
        self.pos.nodes[node as usize].id
    }

    pub(super) fn value(&self, rows: &Rows, seen: &Seen, rich: bool, work: &mut Work) -> Value {
        let mut text = String::new();
        let mut stretches: Vec<(u64, u64, Arc<str>, Value)> = Vec::new();
        let mut open: BTreeMap<Arc<str>, (u64, Value)> = BTreeMap::new();
        let mut rank = 0u64;
        let mut at = self.pos.after(ROOT, work);
        while at != NONE {
            if self.visible(rows, seen, at) {
                text.push(self.scalars[at as usize]);
                if rich {
                    let winners = self.winners(rows, seen, at);
                    let keys: Vec<Arc<str>> = open.keys().cloned().collect();
                    for key in keys {
                        let same = match (winners.get(&key), open.get(&key)) {
                            (Some(value), Some((_, held))) => Values::same(value, held),
                            _ => false,
                        };
                        if !same {
                            if let Some((from, held)) = open.remove(&key) {
                                stretches.push((from, rank, key, held));
                            }
                        }
                    }
                    for (key, value) in winners {
                        open.entry(key).or_insert_with(|| (rank, value.clone()));
                    }
                }
                rank += 1;
            }
            at = self.pos.after(at, work);
        }
        if !rich {
            return Value::String(text);
        }
        for (key, (from, held)) in open {
            stretches.push((from, rank, key, held));
        }
        stretches.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        let marks = stretches
            .into_iter()
            .map(|(from, to, key, value)| {
                let mut mark = Object::with_capacity(4);
                mark.insert("from", Value::Float64(from as f64));
                mark.insert("key", Value::String(key.to_string()));
                mark.insert("to", Value::Float64(to as f64));
                mark.insert("value", value);
                Value::Object(mark)
            })
            .collect();
        let mut out = Object::with_capacity(2);
        out.insert("marks", Value::Array(marks));
        out.insert("text", Value::String(text));
        Value::Object(out)
    }

    fn winners(&self, rows: &Rows, seen: &Seen, node: u32) -> BTreeMap<Arc<str>, &Value> {
        let mut best: BTreeMap<Arc<str>, &Mark> = BTreeMap::new();
        for mark in self.marks.get(&node).map_or(&[][..], Vec::as_slice) {
            if !seen.knows(rows, mark.row) {
                continue;
            }
            match best.get(&mark.key) {
                Some(held)
                    if rows.order((mark.row, mark.index), (held.row, held.index))
                        != Ordering::Greater => {}
                _ => {
                    best.insert(Arc::clone(&mark.key), mark);
                }
            }
        }
        best.into_iter()
            .filter_map(|(key, mark)| mark.value.as_ref().map(|value| (key, value)))
            .collect()
    }
}

#[cfg(feature = "bench")]
impl Text {
    pub(super) fn shape(
        &self,
        rows: &Rows,
        out: &mut value::Writer,
        work: &mut Work,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) {
        let mut at = self.pos.after(ROOT, work);
        while at != NONE {
            let node = &self.pos.nodes[at as usize];
            out.raw(&node.id.bytes());
            out.raw(&self.pos.nodes[node.parent as usize].id.bytes());
            out.bool(node.side == Side::Left);
            dot(out, node.row);
            let mut deleters: Vec<_> = self
                .deleters
                .get(&at)
                .map_or_else(Vec::new, |by| by.iter().map(|row| rows.dot(*row)).collect());
            deleters.sort_unstable();
            out.count(deleters.len());
            for (writer, counter) in deleters {
                out.raw(&writer.0);
                out.u64(counter);
            }
            let mut marks: Vec<_> = self.marks.get(&at).map_or_else(Vec::new, |marks| {
                marks
                    .iter()
                    .map(|mark| {
                        (
                            rows.dot(mark.row),
                            mark.index,
                            &mark.key,
                            mark.value.as_ref(),
                        )
                    })
                    .collect()
            });
            marks.sort_by_key(|mark| (mark.0, mark.1));
            out.count(marks.len());
            for ((writer, counter), index, key, value) in marks {
                out.raw(&writer.0);
                out.u64(counter);
                out.u32(index);
                out.str(key);
                out.option(value, &mut |out, value| value.write(out));
            }
            at = self.pos.after(at, work);
        }
    }
}
