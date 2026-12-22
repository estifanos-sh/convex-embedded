//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use hashbrown::{Equivalent, HashMap};
use rustc_hash::FxBuildHasher;
use storage::ColValue;

use super::heard::Filed;
use super::readers::{Point, Reader, Scan};
use crate::few::Few;
use crate::handlers::tracker::ReadSet;

pub(super) type Filers = Few<Reader>;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, PartialEq, Eq)]
enum Key {
    Text(Arc<str>),
    Value(Arc<[u8]>),
}

impl Key {
    fn probe(&self) -> Probe<'_> {
        match self {
            Self::Text(text) => Probe::Text(text),
            Self::Value(bytes) => Probe::Value(bytes),
        }
    }
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.probe().hash(state);
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Probe<'a> {
    Text(&'a str),
    Value(&'a [u8]),
}

impl Probe<'_> {
    fn key(self) -> Key {
        match self {
            Self::Text(text) => Key::Text(Arc::from(text)),
            Self::Value(bytes) => Key::Value(Arc::from(bytes)),
        }
    }
}

impl Equivalent<Key> for Probe<'_> {
    fn equivalent(&self, key: &Key) -> bool {
        *self == key.probe()
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
pub(super) enum Valued<'v> {
    Text(&'v str),
    Value(Vec<u8>),
}

impl<'v> Valued<'v> {
    pub(super) fn of(value: &'v ColValue) -> Self {
        let bytes = match value {
            ColValue::Text(text) => return Self::Text(text),
            ColValue::Undefined => vec![0],
            ColValue::Null => vec![1],
            ColValue::Integer(value) => [&[2][..], &value.to_be_bytes()].concat(),
            ColValue::PendingCommitTs => [&[2][..], &i64::MAX.to_be_bytes()].concat(),
            ColValue::Real(value) => [&[3][..], &value.to_bits().to_be_bytes()].concat(),
            ColValue::Bool(value) => vec![4, u8::from(*value)],
            ColValue::Compound(_) => value.encode_key(),
        };
        Self::Value(bytes)
    }

    pub(super) fn probe(&self) -> Probe<'_> {
        match self {
            Self::Text(text) => Probe::Text(text),
            Self::Value(bytes) => Probe::Value(bytes),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Slot {
    pub(super) table: u32,
    pub(super) field: u32,
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Scanned {
    slot: Slot,
    scans: Few<Scan>,
}

impl Borrow<Slot> for Box<Scanned> {
    fn borrow(&self) -> &Slot {
        &self.slot
    }
}

impl Ord for Scanned {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.slot.cmp(&other.slot)
    }
}

impl PartialOrd for Scanned {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Scanned {
    fn eq(&self, other: &Self) -> bool {
        self.slot == other.slot
    }
}

impl Eq for Scanned {}

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied, Unreturned
pub(super) struct Row {
    id: Key,
    pub(super) readers: Filers,
    /// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
    fields: Few<Keyed>,
    /// docs/spec/storage/ids.md, Unnamed
    pub(super) unnamed: Filers,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) paired: Filers,
    /// docs/spec/queries/watches.yaml, Unreturned
    edits: Filers,
    /// docs/spec/queries/watches.yaml, Unreturned
    results: Filers,
    /// docs/spec/runtime/dispatch.yaml, Readers
    scans: Few<Box<Scanned>>,
}

impl Row {
    const fn is_empty(&self) -> bool {
        self.scans.is_empty()
            && self.readers.is_empty()
            && self.fields.is_empty()
            && self.unnamed.is_empty()
            && self.paired.is_empty()
            && self.edits.is_empty()
            && self.results.is_empty()
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fielded {
    Read,
    Shown,
}

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
#[derive(Default)]
pub(super) struct Field {
    read: Filers,
    shown: Filers,
}

impl Field {
    const fn of(&mut self, kind: Fielded) -> &mut Filers {
        match kind {
            Fielded::Read => &mut self.read,
            Fielded::Shown => &mut self.shown,
        }
    }

    pub(super) fn readers(&self) -> impl Iterator<Item = &Reader> {
        self.read.iter().chain(&self.shown)
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq)]
struct Number(u32);

impl Ord for Number {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        #[cfg(feature = "counters")]
        crate::FIELDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.cmp(&other.0)
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Keyed {
    number: Number,
    field: Field,
}

impl Borrow<Number> for Keyed {
    fn borrow(&self) -> &Number {
        &self.number
    }
}

impl Ord for Keyed {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.number.cmp(&other.number)
    }
}

impl PartialOrd for Keyed {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Keyed {
    fn eq(&self, other: &Self) -> bool {
        self.number == other.number
    }
}

impl Eq for Keyed {}

impl Row {
    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn scans(&self, slot: Slot) -> impl Iterator<Item = &Scan> {
        self.scans
            .get(&slot)
            .into_iter()
            .flat_map(|scanned| &scanned.scans)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn scan(&mut self, slot: Slot, scan: Scan) -> bool {
        let mut scanned = self.scans.take(&slot).unwrap_or_else(|| {
            Box::new(Scanned {
                slot,
                scans: Few::Empty,
            })
        });
        let filed = scanned.scans.insert(scan);
        self.scans.insert(scanned);
        filed
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn unscan(&mut self, slot: Slot, point: &Point) -> bool {
        let Some(mut scanned) = self.scans.take(&slot) else {
            return false;
        };
        let removed = scanned.scans.remove(point);
        if !scanned.scans.is_empty() {
            self.scans.insert(scanned);
        }
        removed
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn field(&self, field: u32) -> Option<&Field> {
        self.fields.get(&Number(field)).map(|keyed| &keyed.field)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn file(&mut self, fields: &[u32], kind: Fielded, reader: Reader) {
        for field in fields {
            let number = Number(*field);
            let mut keyed = self.fields.take(&number).unwrap_or_else(|| Keyed {
                number,
                field: Field::default(),
            });
            keyed.field.of(kind).insert(reader);
            self.fields.insert(keyed);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn unfile(&mut self, fields: &[u32], kind: Fielded, reader: Reader) {
        for field in fields {
            if let Some(mut keyed) = self.fields.take(&Number(*field)) {
                keyed.field.of(kind).remove(&reader);
                if !keyed.field.read.is_empty() || !keyed.field.shown.is_empty() {
                    self.fields.insert(keyed);
                }
            }
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Default)]
pub(super) struct Records {
    numbers: HashMap<Key, u32, FxBuildHasher>,
    rows: Vec<Option<Row>>,
    free: Vec<u32>,
}

impl Records {
    pub(super) fn get(&self, id: &str) -> Option<&Row> {
        self.find(Probe::Text(id))
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn find(&self, key: Probe<'_>) -> Option<&Row> {
        self.rows.get(*self.numbers.get(&key)? as usize)?.as_ref()
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn enter(&mut self, id: &Arc<str>) -> u32 {
        self.number_of(Probe::Text(id), || Key::Text(Arc::clone(id)))
    }

    fn number_of(&mut self, probe: Probe<'_>, key: impl FnOnce() -> Key) -> u32 {
        if let Some(number) = self.numbers.get(&probe) {
            return *number;
        }
        let id = key();
        let row = Row {
            id: id.clone(),
            readers: Filers::Empty,
            fields: Few::Empty,
            unnamed: Filers::Empty,
            paired: Filers::Empty,
            edits: Filers::Empty,
            results: Filers::Empty,
            scans: Few::Empty,
        };
        let number = if let Some(number) = self.free.pop() {
            if let Some(slot) = self.rows.get_mut(number as usize) {
                *slot = Some(row);
            }
            number
        } else {
            let number = u32::try_from(self.rows.len()).unwrap_or(u32::MAX);
            self.rows.push(Some(row));
            number
        };
        self.numbers.insert(id, number);
        number
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn with(&mut self, id: &Arc<str>, change: impl FnOnce(&mut Row)) {
        let number = self.enter(id);
        self.change(number, change);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn held(&mut self, id: &str, change: impl FnOnce(&mut Row)) {
        self.held_by(Probe::Text(id), change);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn held_by(&mut self, key: Probe<'_>, change: impl FnOnce(&mut Row)) {
        if let Some(number) = self.numbers.get(&key).copied() {
            self.change(number, change);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn with_by(&mut self, key: Probe<'_>, change: impl FnOnce(&mut Row)) {
        let number = self.number_of(key, || key.key());
        self.change(number, change);
    }

    fn change(&mut self, number: u32, change: impl FnOnce(&mut Row)) {
        let Some(slot) = self.rows.get_mut(number as usize) else {
            return;
        };
        let Some(row) = slot.as_mut() else {
            return;
        };
        change(row);
        if row.is_empty()
            && let Some(row) = slot.take()
        {
            self.numbers.remove(&row.id);
            self.free.push(number);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn share(&self, reads: &mut ReadSet) {
        let share = |id: &mut Arc<str>| {
            if let Some((Key::Text(held), _)) = self.numbers.get_key_value(&Probe::Text(id))
                && !Arc::ptr_eq(held, id)
            {
                *id = Arc::clone(held);
            }
        };
        reads
            .docs
            .values_mut()
            .flat_map(|ids| ids.iter_mut())
            .for_each(share);
        reads.unnamed.iter_mut().for_each(share);
        reads.paired.iter_mut().for_each(share);
        reads.shown.iter_mut().for_each(|row| share(&mut row.id));
    }

    pub(super) fn number(&self, id: &str) -> Option<u32> {
        self.numbers.get(&Probe::Text(id)).copied()
    }

    pub(super) fn id(&self, number: u32) -> Option<&str> {
        match &self.rows.get(number as usize)?.as_ref()?.id {
            Key::Text(id) => Some(id),
            Key::Value(_) => None,
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn hear(&mut self, id: &str, shared: Option<&Arc<str>>, watch: Reader) -> u32 {
        let number = match self.number(id) {
            Some(number) => number,
            None => self.enter(&shared.map_or_else(|| Arc::from(id), Arc::clone)),
        };
        self.change(number, |row| {
            row.edits.insert(watch);
        });
        number
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn unhear(&mut self, number: u32, watch: Reader) {
        self.change(number, |row| {
            row.edits.remove(&watch);
        });
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn results(&mut self, watch: Reader, filed: &mut Filed, ids: &[Arc<str>]) {
        let mut now: Vec<u32> = ids.iter().map(|id| self.enter(id)).collect();
        now.sort_unstable();
        now.dedup();
        let held = std::mem::take(&mut filed.results);
        let (mut gone, mut came) = (held.iter().peekable(), now.iter().peekable());
        loop {
            let order = match (gone.peek(), came.peek()) {
                (None, None) => break,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(left), Some(right)) => left.cmp(right),
            };
            match order {
                std::cmp::Ordering::Less => {
                    if let Some(number) = gone.next() {
                        self.change(*number, |row| {
                            row.results.remove(&watch);
                        });
                    }
                }
                std::cmp::Ordering::Greater => {
                    if let Some(number) = came.next() {
                        self.change(*number, |row| {
                            row.results.insert(watch);
                        });
                    }
                }
                std::cmp::Ordering::Equal => {
                    gone.next();
                    came.next();
                }
            }
        }
        filed.results = now;
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn unfile(
        &mut self,
        watch: Reader,
        filed: &mut Filed,
        edits: impl Iterator<Item = u32>,
    ) {
        for number in edits {
            self.unhear(number, watch);
        }
        self.results(watch, filed, &[]);
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub(super) fn returned(&self, id: &str) -> Option<Reader> {
        self.get(id)?.results.first().copied()
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn heard(&self, id: &str) -> impl Iterator<Item = Reader> + use<'_> {
        self.get(id)
            .into_iter()
            .flat_map(|row| row.edits.iter().chain(&row.results))
            .copied()
    }
}
