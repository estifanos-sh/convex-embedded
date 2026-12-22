//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::heard::Filed;
use super::readers::Reader;
use crate::few::Few;
use crate::handlers::tracker::ReadSet;

pub(super) type Filers = Few<Reader>;

/// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied, Unreturned
pub(super) struct Row {
    id: Arc<str>,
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
}

impl Row {
    const fn is_empty(&self) -> bool {
        self.readers.is_empty()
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
    numbers: FxHashMap<Arc<str>, u32>,
    rows: Vec<Option<Row>>,
    free: Vec<u32>,
}

impl Records {
    pub(super) fn get(&self, id: &str) -> Option<&Row> {
        self.rows.get(*self.numbers.get(id)? as usize)?.as_ref()
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn enter(&mut self, id: &Arc<str>) -> u32 {
        if let Some(number) = self.numbers.get(&**id) {
            return *number;
        }
        let row = Row {
            id: Arc::clone(id),
            readers: Filers::Empty,
            fields: Few::Empty,
            unnamed: Filers::Empty,
            paired: Filers::Empty,
            edits: Filers::Empty,
            results: Filers::Empty,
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
        self.numbers.insert(Arc::clone(id), number);
        number
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn with(&mut self, id: &Arc<str>, change: impl FnOnce(&mut Row)) {
        let number = self.enter(id);
        self.change(number, change);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn held(&mut self, id: &str, change: impl FnOnce(&mut Row)) {
        if let Some(number) = self.numbers.get(id).copied() {
            self.change(number, change);
        }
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
            if let Some((held, _)) = self.numbers.get_key_value(&**id)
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
        self.numbers.get(id).copied()
    }

    pub(super) fn id(&self, number: u32) -> Option<&str> {
        self.rows.get(number as usize)?.as_ref().map(|row| &*row.id)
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

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn heard(&self, id: &str) -> impl Iterator<Item = Reader> + use<'_> {
        self.get(id)
            .into_iter()
            .flat_map(|row| row.edits.iter().chain(&row.results))
            .copied()
    }
}
