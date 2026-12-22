//! docs/spec/runtime/dispatch.yaml, Readers

use std::borrow::Borrow;
use std::hash::BuildHasher;
use std::sync::Arc;

use hashbrown::HashTable;
use rustc_hash::FxBuildHasher;

use super::heard::Filed;
use super::readers::{Point, Reader, Scan};
use crate::few::Few;
use crate::handlers::tracker::{Key, Probe, ReadSet};

pub(super) type Filers = Few<Reader>;

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub(super) table: u32,
    pub(super) field: u32,
}

impl Ord for Slot {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        #[cfg(feature = "counters")]
        crate::SHAPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.table
            .cmp(&other.table)
            .then(self.field.cmp(&other.field))
    }
}

impl PartialOrd for Slot {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Slot {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Slot {}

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
    /// docs/spec/runtime/dispatch.yaml, Readers, Localized; docs/spec/storage/ids.md, Unnamed;
    /// docs/spec/queries/watches.yaml, Unreturned
    holders: Holders<()>,
    /// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
    fields: Holders<Number>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    scans: Few<Box<Scanned>>,
    /// docs/spec/sync/pages.yaml, Fingerprint
    named: u32,
}

impl Row {
    const fn is_empty(&self) -> bool {
        self.scans.is_empty()
            && self.holders.0.is_empty()
            && self.fields.0.is_empty()
            && self.named == 0
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn hold(&mut self, role: Role, watch: Reader) {
        self.holders.hold((), role, watch);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn drop(&mut self, role: Role, watch: Reader) {
        self.holders.drop((), role, watch);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn holding(&self, roles: &[Role]) -> impl Iterator<Item = Reader> + use<'_> {
        self.holders.holding((), roles)
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Read,
    /// docs/spec/storage/ids.md, Unnamed
    Unnamed,
    /// docs/spec/runtime/dispatch.yaml, Localized
    Paired,
    /// docs/spec/queries/watches.yaml, Unreturned
    Edit,
    /// docs/spec/queries/watches.yaml, Unreturned
    Result,
    /// docs/spec/queries/watches.yaml, Copied
    Shown,
}

impl Role {
    const fn bit(self) -> u8 {
        1 << self as u8
    }

    fn mask(roles: &[Self]) -> u8 {
        roles.iter().fold(0, |mask, role| mask | role.bit())
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Clone, Copy, PartialEq, Eq)]
struct Holder<K> {
    key: K,
    roles: u8,
    watch: Reader,
}

impl<K: Copy> Holder<K> {
    /// docs/spec/runtime/dispatch.yaml, Readers
    fn read(self) -> (u8, Reader) {
        #[cfg(feature = "counters")]
        crate::HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (self.roles, self.watch)
    }
}

impl<K: Ord> Ord for Holder<K> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        #[cfg(feature = "counters")]
        crate::HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.key
            .cmp(&other.key)
            .then(self.roles.cmp(&other.roles))
            .then(self.watch.cmp(&other.watch))
    }
}

impl<K: Ord> PartialOrd for Holder<K> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
struct Holders<K>(Few<Holder<K>>);

impl<K> Default for Holders<K> {
    fn default() -> Self {
        Self(Few::Empty)
    }
}

impl<K: Copy + Ord> Holders<K> {
    const fn at(key: K, roles: u8, watch: Reader) -> Holder<K> {
        Holder { key, roles, watch }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn sets(&self, key: K) -> impl Iterator<Item = u8> + use<'_, K> {
        let mut from = Some(1u8);
        std::iter::from_fn(move || {
            let first = self
                .0
                .range(
                    &Self::at(key, from?, 0),
                    &Self::at(key, u8::MAX, Reader::MAX),
                )
                .next()?;
            let (set, _) = first.read();
            from = set.checked_add(1);
            Some(set)
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn holding(&self, key: K, roles: &[Role]) -> impl Iterator<Item = Reader> + use<'_, K> {
        let mask = Role::mask(roles);
        self.sets(key)
            .filter(move |set| set & mask != 0)
            .flat_map(move |set| {
                self.0
                    .range(&Self::at(key, set, 0), &Self::at(key, set, Reader::MAX))
                    .map(|held| held.read().1)
            })
    }

    fn roles(&self, key: K, watch: Reader) -> Option<u8> {
        self.sets(key)
            .find(|set| self.0.get(&Self::at(key, *set, watch)).is_some())
    }

    fn hold(&mut self, key: K, role: Role, watch: Reader) {
        let roles = self.roles(key, watch).unwrap_or(0);
        if roles & role.bit() == 0 {
            self.0.remove(&Self::at(key, roles, watch));
            self.0.insert(Self::at(key, roles | role.bit(), watch));
        }
    }

    fn drop(&mut self, key: K, role: Role, watch: Reader) {
        let Some(roles) = self
            .roles(key, watch)
            .filter(|roles| roles & role.bit() != 0)
        else {
            return;
        };
        self.0.remove(&Self::at(key, roles, watch));
        if roles != role.bit() {
            self.0.insert(Self::at(key, roles & !role.bit(), watch));
        }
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

    /// docs/spec/runtime/dispatch.yaml, Readers; docs/spec/queries/watches.yaml, Copied
    pub(super) fn readers(&self, field: u32) -> impl Iterator<Item = Reader> + use<'_> {
        self.fields
            .holding(Number(field), &[Role::Read, Role::Shown])
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn file(&mut self, fields: &[u32], kind: Role, reader: Reader) {
        for field in fields {
            self.fields.hold(Number(*field), kind, reader);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn unfile(&mut self, fields: &[u32], kind: Role, reader: Reader) {
        for field in fields {
            self.fields.drop(Number(*field), kind, reader);
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Default)]
struct Slab {
    chunks: Vec<Box<[Option<Row>]>>,
    len: u32,
}

impl Slab {
    /// docs/spec/runtime/dispatch.yaml, Readers
    const ALLOCATION_GRANULARITY: u32 = 256;

    fn get(&self, number: u32) -> Option<&Row> {
        self.chunks
            .get((number / Self::ALLOCATION_GRANULARITY) as usize)?
            .get((number % Self::ALLOCATION_GRANULARITY) as usize)?
            .as_ref()
    }

    fn slot(&mut self, number: u32) -> Option<&mut Option<Row>> {
        self.chunks
            .get_mut((number / Self::ALLOCATION_GRANULARITY) as usize)?
            .get_mut((number % Self::ALLOCATION_GRANULARITY) as usize)
    }

    fn push(&mut self, row: Row) -> u32 {
        let number = self.len;
        if number.is_multiple_of(Self::ALLOCATION_GRANULARITY) {
            self.chunks.push(
                std::iter::repeat_with(|| None)
                    .take(Self::ALLOCATION_GRANULARITY as usize)
                    .collect(),
            );
        }
        if let Some(slot) = self.slot(number) {
            *slot = Some(row);
        }
        self.len = self.len.saturating_add(1);
        number
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
#[derive(Default)]
pub(super) struct Records {
    numbers: HashTable<u32>,
    rows: Slab,
    free: Vec<u32>,
    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    names: u64,
    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    misnamed: u64,
}

impl Records {
    pub(super) fn get(&self, id: &str) -> Option<&Row> {
        self.find(Probe::Text(id))
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn find(&self, key: Probe<'_>) -> Option<&Row> {
        self.rows.get(self.number_at(key)?)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn hash(key: Probe<'_>) -> u64 {
        FxBuildHasher.hash_one(key)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn number_at(&self, key: Probe<'_>) -> Option<u32> {
        self.numbers
            .find(Self::hash(key), |number| {
                self.rows
                    .get(*number)
                    .is_some_and(|row| row.id.probe() == key)
            })
            .copied()
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn enter(&mut self, id: &Arc<str>) -> u32 {
        self.number_of(Probe::Text(id), || Key::Text(Arc::clone(id)))
    }

    fn number_of(&mut self, probe: Probe<'_>, key: impl FnOnce() -> Key) -> u32 {
        if let Some(number) = self.number_at(probe) {
            return number;
        }
        let row = Row {
            id: key(),
            holders: Holders::default(),
            fields: Holders::default(),
            scans: Few::Empty,
            named: 0,
        };
        let number = if let Some(number) = self.free.pop() {
            if let Some(slot) = self.rows.slot(number) {
                *slot = Some(row);
            }
            number
        } else {
            self.rows.push(row)
        };
        let rows = &self.rows;
        self.numbers
            .insert_unique(Self::hash(probe), number, |number| {
                rows.get(*number)
                    .map_or_default(|row| Self::hash(row.id.probe()))
            });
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
        if let Some(number) = self.number_at(key) {
            self.change(number, change);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn with_key(&mut self, key: &Key, change: impl FnOnce(&mut Row)) {
        let number = self.number_of(key.probe(), || key.clone());
        self.change(number, change);
    }

    fn change(&mut self, number: u32, change: impl FnOnce(&mut Row)) {
        let Some(slot) = self.rows.slot(number) else {
            return;
        };
        let Some(row) = slot.as_mut() else {
            return;
        };
        change(row);
        if row.is_empty()
            && let Some(row) = slot.take()
        {
            if let Ok(held) = self
                .numbers
                .find_entry(Self::hash(row.id.probe()), |held| *held == number)
            {
                held.remove();
            }
            self.free.push(number);
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(super) fn name(&mut self, id: &Arc<str>) -> u32 {
        let number = self.enter(id);
        self.rename(number);
        number
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(super) fn rename(&mut self, number: u32) {
        self.change(number, |row| row.named = row.named.saturating_add(1));
        #[cfg(feature = "counters")]
        {
            self.names += 1;
        }
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(super) fn unname(&mut self, number: u32) {
        #[cfg(feature = "counters")]
        match self.rows.get(number) {
            Some(row) if row.named > 0 => self.names -= 1,
            _ => self.misnamed += 1,
        }
        self.change(number, |row| row.named = row.named.saturating_sub(1));
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    pub(super) const fn named(&self) -> (u64, u64) {
        (self.names, self.misnamed)
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn share(&self, reads: &mut ReadSet) {
        let share = |id: &mut Arc<str>| self.intern(id);
        reads
            .docs
            .values_mut()
            .flat_map(|ids| ids.iter_mut())
            .for_each(share);
        reads.unnamed.iter_mut().for_each(share);
        reads.paired.iter_mut().for_each(share);
        reads
            .shown
            .iter_mut()
            .flat_map(|rows| rows.ids.iter_mut())
            .for_each(share);
        reads
            .points
            .iter_mut()
            .flat_map(|point| point.values.iter_mut())
            .for_each(|value| self.intern_key(value));
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    fn intern_key(&self, key: &mut Key) {
        match key {
            Key::Text(id) => self.intern(id),
            Key::Value(bytes) => {
                if let Some(Key::Value(held)) = self.find(Probe::Value(bytes)).map(|row| &row.id)
                    && !Arc::ptr_eq(held, bytes)
                {
                    *bytes = Arc::clone(held);
                }
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn intern(&self, id: &mut Arc<str>) {
        if let Some(Key::Text(held)) = self.get(id).map(|row| &row.id)
            && !Arc::ptr_eq(held, id)
        {
            *id = Arc::clone(held);
        }
    }

    pub(super) fn number(&self, id: &str) -> Option<u32> {
        self.number_at(Probe::Text(id))
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(super) fn named_id(&self, number: u32) -> Option<&Arc<str>> {
        match &self.rows.get(number)?.id {
            Key::Text(id) => Some(id),
            Key::Value(_) => None,
        }
    }

    pub(super) fn id(&self, number: u32) -> Option<&str> {
        self.named_id(number).map(|id| &**id)
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn hear(&mut self, id: &str, shared: Option<&Arc<str>>, watch: Reader) -> u32 {
        let number = match self.number(id) {
            Some(number) => number,
            None => self.enter(&shared.map_or_else(|| Arc::from(id), Arc::clone)),
        };
        self.change(number, |row| {
            row.hold(Role::Edit, watch);
        });
        number
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn unhear(&mut self, number: u32, watch: Reader) {
        self.change(number, |row| {
            row.drop(Role::Edit, watch);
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
                            row.drop(Role::Result, watch);
                        });
                    }
                }
                std::cmp::Ordering::Greater => {
                    if let Some(number) = came.next() {
                        self.change(*number, |row| {
                            row.hold(Role::Result, watch);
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
        self.get(id)?.holding(&[Role::Result]).next()
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn heard(&self, id: &str) -> impl Iterator<Item = Reader> + use<'_> {
        self.get(id)
            .into_iter()
            .flat_map(|row| row.holding(&[Role::Edit, Role::Result]))
    }
}
