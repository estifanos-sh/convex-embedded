use std::cmp::Ordering;
use std::collections::BTreeMap;

use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::key::Key;

use super::Work;
use super::rows::{FLOOR, NONE, Rows, Seen};

pub(super) struct Entry {
    pub(super) row: u32,
    pub(super) index: u32,
    pub(super) value: Option<Value>,
}

/// docs/spec/fields/conflicts.yaml, Keyed
#[derive(Default)]
pub(super) struct Register(Vec<Entry>);

/// Room for one more, doubling from one: a `Vec`'s own first growth opens four slots, and most
/// registers and marked scalars never hold a second.
pub(super) fn grow<T>(held: &mut Vec<T>) {
    if held.len() == held.capacity() {
        held.reserve_exact(held.len().max(1));
    }
}

fn span<T>(entries: &[T], rows: &Rows, row: u32, dot: &dyn Fn(&T) -> (u32, u32)) -> (usize, usize) {
    let low = entries.partition_point(|entry| rows.order(dot(entry), (row, 0)) == Ordering::Less);
    let high = entries
        .partition_point(|entry| rows.order(dot(entry), (row, u32::MAX)) != Ordering::Greater);
    (low, high)
}

impl Register {
    pub(super) fn seeded(value: Option<Value>) -> Self {
        Self(vec![Entry {
            row: FLOOR,
            index: 0,
            value,
        }])
    }

    pub(super) fn at(row: u32, index: u32, value: Option<Value>) -> Self {
        Self(vec![Entry { row, index, value }])
    }

    pub(super) fn top(&self) -> Option<&Entry> {
        self.0.last()
    }

    pub(super) fn winner(&self) -> Option<&Value> {
        self.0.last().and_then(|entry| entry.value.as_ref())
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(&self, out: &mut Bytes) {
        match self.0.last() {
            None => out.byte(0),
            Some(Entry { value: None, .. }) => out.byte(1),
            Some(Entry {
                value: Some(value), ..
            }) => {
                out.byte(2);
                value.write(out);
            }
        }
    }

    pub(super) fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(match reader.tag(3)? {
            0 => Self::default(),
            1 => Self::seeded(None),
            _ => Self::seeded(Some(Value::read(reader)?)),
        })
    }

    pub(super) fn push(&mut self, rows: &Rows, row: u32, index: u32, value: Option<Value>) {
        let at = self.0.partition_point(|entry| {
            rows.order((entry.row, entry.index), (row, index)) == Ordering::Less
        });
        grow(&mut self.0);
        self.0.insert(at, Entry { row, index, value });
    }

    pub(super) fn holds(&self, rows: &Rows, row: u32, index: u32) -> bool {
        let (low, high) = span(&self.0, rows, row, &|entry| (entry.row, entry.index));
        self.0[low..high].iter().any(|entry| entry.index == index)
    }

    pub(super) fn drop(&mut self, rows: &Rows, row: u32, index: u32) {
        let (low, high) = span(&self.0, rows, row, &|entry| (entry.row, entry.index));
        if let Some(at) = (low..high).find(|at| self.0[*at].index == index) {
            self.0.remove(at);
        }
    }

    pub(super) fn take(&mut self, rows: &Rows, row: u32) -> Vec<Entry> {
        let (low, high) = span(&self.0, rows, row, &|entry| (entry.row, entry.index));
        self.0.drain(low..high).collect()
    }

    pub(super) fn put(&mut self, rows: &Rows, taken: Vec<Entry>) {
        for entry in taken {
            self.push(rows, entry.row, entry.index, entry.value);
        }
    }

    pub(super) fn best(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> Option<&Entry> {
        if seen.whole() {
            return self.0.last();
        }
        for entry in self.0.iter().rev() {
            if seen.knows(rows.dot(entry.row)) {
                return Some(entry);
            }
            work.corrected += 1;
        }
        None
    }

    pub(super) fn value(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> Option<&Value> {
        self.best(rows, seen, work)
            .and_then(|entry| entry.value.as_ref())
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn purge(&mut self, covered: &dyn Fn(u32) -> bool) {
        let Some(last) = self.0.iter().rposition(|entry| covered(entry.row)) else {
            return;
        };
        let mut at = 0;
        self.0.retain(|entry| {
            let keep = at == last || !covered(entry.row);
            at += 1;
            keep
        });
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
pub(super) struct Map(pub BTreeMap<String, Register>, pub bool);

fn reached<'a>(
    registers: impl Iterator<Item = &'a Register>,
    rows: &Rows,
    seen: &Seen,
    work: &mut Work,
) -> bool {
    let mut reached = false;
    for register in registers {
        reached |= register.best(rows, seen, work).is_some();
    }
    reached
}

impl Map {
    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(&self, out: &mut Bytes, declared: &dyn Fn(&str) -> bool) {
        let kept: Vec<_> = self
            .0
            .iter()
            .filter(|(key, register)| register.winner().is_some() || declared(key))
            .collect();
        out.bool(kept.is_empty() && (self.1 || !self.0.is_empty()));
        out.count(kept.len());
        for (key, register) in kept {
            out.str(key);
            register.encode(out);
        }
    }

    pub(super) fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let mut out = Self(BTreeMap::new(), reader.bool()?);
        for _ in 0..reader.count()? {
            let key = reader.str()?;
            out.0.insert(key, Register::decode(reader)?);
        }
        Ok(out)
    }

    pub(super) fn drop(&mut self, rows: &Rows, key: &str, row: u32, index: u32) {
        if let Some(register) = self.0.get_mut(key) {
            register.drop(rows, row, index);
            if register.is_empty() {
                self.0.remove(key);
            }
        }
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.1 || reached(self.0.values(), rows, seen, work)
    }

    pub(super) fn plain(&self, rows: &Rows, seen: &Seen, work: &mut Work, out: &mut Object) {
        for (key, register) in &self.0 {
            if let Some(value) = register.value(rows, seen, work) {
                out.insert(key.as_str(), value.clone());
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Set(pub BTreeMap<Vec<u8>, Register>, pub bool);

impl Set {
    pub(super) fn encode(&self, out: &mut Bytes) {
        let members: Vec<&Value> = self.0.values().filter_map(Register::winner).collect();
        out.bool(members.is_empty() && (self.1 || !self.0.is_empty()));
        out.count(members.len());
        for value in members {
            value.write(out);
        }
    }

    pub(super) fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let mut out = Self(BTreeMap::new(), reader.bool()?);
        for _ in 0..reader.count()? {
            let value = Value::read(reader)?;
            out.0.insert(Key::of(&value), Register::seeded(Some(value)));
        }
        Ok(out)
    }

    pub(super) fn member(&mut self, value: &Value) -> &mut Register {
        self.0.entry(Key::of(value)).or_default()
    }

    pub(super) fn drop(&mut self, rows: &Rows, value: &Value, row: u32, index: u32) {
        let key = Key::of(value);
        if let Some(register) = self.0.get_mut(&key) {
            register.drop(rows, row, index);
            if register.is_empty() {
                self.0.remove(&key);
            }
        }
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.1 || reached(self.0.values(), rows, seen, work)
    }

    pub(super) fn members(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> Vec<Value> {
        self.0
            .values()
            .filter_map(|register| register.value(rows, seen, work).cloned())
            .collect()
    }
}

/// docs/spec/fields/conflicts.yaml, Exact
#[derive(Default)]
pub(super) struct Count {
    entries: Vec<(u32, u32, i64)>,
    total: i128,
    collapsed: bool,
}

impl Count {
    pub(super) fn encode(&self, out: &mut Bytes) {
        out.raw(&self.total.to_be_bytes());
        out.bool(self.collapsed || !self.entries.is_empty());
    }

    pub(super) fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            entries: Vec::new(),
            total: i128::from_be_bytes(reader.array::<16>()?),
            collapsed: reader.bool()?,
        })
    }

    pub(super) fn push(&mut self, rows: &Rows, row: u32, index: u32, diff: i64) {
        let at = self.entries.partition_point(|entry| {
            rows.order((entry.0, entry.1), (row, index)) == Ordering::Less
        });
        self.entries.insert(at, (row, index, diff));
        self.total += i128::from(diff);
    }

    pub(super) fn drop(&mut self, rows: &Rows, row: u32, index: u32) {
        let (low, high) = span(&self.entries, rows, row, &|entry| (entry.0, entry.1));
        if let Some(at) = (low..high).find(|at| self.entries[*at].1 == index) {
            self.total -= i128::from(self.entries.remove(at).2);
        }
    }

    pub(super) fn take(&mut self, rows: &Rows, row: u32) -> Vec<(u32, u32, i64)> {
        let (low, high) = span(&self.entries, rows, row, &|entry| (entry.0, entry.1));
        let taken: Vec<_> = self.entries.drain(low..high).collect();
        for entry in &taken {
            self.total -= i128::from(entry.2);
        }
        taken
    }

    pub(super) fn put(&mut self, rows: &Rows, taken: Vec<(u32, u32, i64)>) {
        for (row, index, diff) in taken {
            self.push(rows, row, index, diff);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty() && !self.collapsed
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.collapsed
            || self.entries.iter().any(|(row, _, _)| {
                let known = seen.knows(rows.dot(*row));
                work.corrected += u64::from(!known);
                known
            })
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/fields/conflicts.yaml, Exact: one rounding, at the end"
    )]
    pub(super) fn value(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> f64 {
        let mut sum = self.total;
        if !seen.whole() && seen.low != NONE {
            for (row, index, diff) in self.entries.iter().rev() {
                if rows.order((*row, *index), (seen.low, 0)) == Ordering::Less {
                    break;
                }
                work.corrected += 1;
                if !seen.knows(rows.dot(*row)) {
                    sum -= i128::from(*diff);
                }
            }
        }
        sum as f64
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn purge(&mut self, covered: &dyn Fn(u32) -> bool) {
        let held = self.entries.len();
        self.entries.retain(|(row, _, _)| !covered(*row));
        self.collapsed |= self.entries.len() != held;
    }

    #[cfg(feature = "bench")]
    pub(super) fn entries(&self) -> &[(u32, u32, i64)] {
        &self.entries
    }
}
