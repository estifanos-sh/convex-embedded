use std::cmp::Ordering;
use std::collections::BTreeMap;

use value::{Object, Value};

use crate::key::Key;

use super::rows::{Rows, Seen};

pub(super) struct Entry {
    pub(super) row: u32,
    pub(super) index: u32,
    pub(super) value: Option<Value>,
}

/// docs/spec/fields/conflicts.yaml, Keyed
#[derive(Default)]
pub(super) struct Register(Vec<Entry>);

impl Register {
    pub(super) fn push(&mut self, row: u32, index: u32, value: Option<Value>) {
        self.0.push(Entry { row, index, value });
    }

    pub(super) fn drop(&mut self, row: u32, index: u32) {
        self.0
            .retain(|entry| entry.row != row || entry.index != index);
    }

    pub(super) fn best(&self, rows: &Rows, seen: &Seen) -> Option<&Entry> {
        let mut best: Option<&Entry> = None;
        for entry in &self.0 {
            if !seen.knows(rows, entry.row) {
                continue;
            }
            if best.is_none_or(|held| {
                rows.order((entry.row, entry.index), (held.row, held.index)) == Ordering::Greater
            }) {
                best = Some(entry);
            }
        }
        best
    }

    pub(super) fn value(&self, rows: &Rows, seen: &Seen) -> Option<&Value> {
        self.best(rows, seen).and_then(|entry| entry.value.as_ref())
    }

    #[cfg(feature = "bench")]
    pub(super) fn entries(&self) -> &[Entry] {
        &self.0
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Map(pub BTreeMap<String, Register>);

impl Map {
    pub(super) fn drop(&mut self, key: &str, row: u32, index: u32) {
        if let Some(register) = self.0.get_mut(key) {
            register.drop(row, index);
            if register.is_empty() {
                self.0.remove(key);
            }
        }
    }

    pub(super) fn plain(&self, rows: &Rows, seen: &Seen, out: &mut Object) {
        for (key, register) in &self.0 {
            if let Some(value) = register.value(rows, seen) {
                out.insert(key.as_str(), value.clone());
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Set(pub BTreeMap<Vec<u8>, Register>);

impl Set {
    pub(super) fn member(&mut self, value: &Value) -> &mut Register {
        self.0.entry(Key::of(value)).or_default()
    }

    pub(super) fn drop(&mut self, value: &Value, row: u32, index: u32) {
        let key = Key::of(value);
        if let Some(register) = self.0.get_mut(&key) {
            register.drop(row, index);
            if register.is_empty() {
                self.0.remove(&key);
            }
        }
    }

    pub(super) fn members(&self, rows: &Rows, seen: &Seen) -> Vec<Value> {
        self.0
            .values()
            .filter_map(|register| register.value(rows, seen).cloned())
            .collect()
    }
}

/// docs/spec/fields/conflicts.yaml, Exact
#[derive(Default)]
pub(super) struct Count(pub Vec<(u32, u32, i64)>);

impl Count {
    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/fields/conflicts.yaml, Exact: one rounding, at the end"
    )]
    pub(super) fn value(&self, rows: &Rows, seen: &Seen) -> f64 {
        let mut sum: i128 = 0;
        for (row, _, diff) in &self.0 {
            if seen.knows(rows, *row) {
                sum += i128::from(*diff);
            }
        }
        sum as f64
    }
}
