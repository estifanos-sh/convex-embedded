//! What each pending record's fold read of a keyed container by the name it touched, ordered by the
//! record's rank: a landed record and a pending one below it disagree only where they touch one
//! name, or a prefix, in an order that matters (docs/spec/sync/peers.yaml, Released).

use std::collections::BTreeSet;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use sequence::chunk::fold::{Doc, Touch};
use sequence::chunk::items::ItemId;
use sequence::chunk::key::{Author, Minter, Who};

use super::containers::Rank;
use super::readers::{FIRST_DOT, FIRST_RANK, place, placed};
use super::record::{Dot, Place};

type Readers = BTreeSet<(Rank, Dot)>;

pub(super) type ItemKey = (u64, i64);

const NAMED: u64 = 1 << u32::BITS;
const MINTED: u64 = NAMED << 1;

pub(super) const WRITER_BITS: u32 = u32::BITS + 2;

const _: () = assert!((MINTED | NAMED | (NAMED - 1)) >> WRITER_BITS == 0);
const LAST_RANK: Rank = (u64::MAX, u32::MAX, u64::MAX, i64::MAX);
const LAST_DOT: Dot = Dot {
    place: Place::Member(u32::MAX - 1),
    counter: i64::MAX,
};

pub(super) fn item_key(id: &ItemId) -> ItemKey {
    let (named, number): (u64, u32) = match id.author.who() {
        Who::Index(index) => (0, index),
        Who::Named(place) => (NAMED, place),
    };
    let minter = if id.author.minter() == Minter::Deployment {
        MINTED
    } else {
        0
    };
    (minter | named | u64::from(number), id.counter)
}

pub(super) fn item_id((who, counter): ItemKey) -> ItemId {
    let number = u32::try_from(who & u64::from(u32::MAX)).unwrap_or_default();
    ItemId {
        author: Author::new(
            if who & NAMED == 0 {
                Who::Index(number)
            } else {
                Who::Named(number)
            },
            if who & MINTED == 0 {
                Minter::Device
            } else {
                Minter::Deployment
            },
        ),
        counter,
    }
}

type NameKey = (u64, u8);

const fn touched(touch: Touch) -> u8 {
    match touch {
        Touch::Put => 0,
        Touch::Sum => 1,
        Touch::Read => 2,
    }
}

type Numbers = FxHashMap<Arc<[u8]>, (u64, usize)>;

pub(super) type Stand = (usize, bool);

#[derive(Default)]
pub(super) struct Numbered {
    names: FxHashMap<Stand, Numbers>,
    given: u64,
}

impl Numbered {
    pub(super) fn clear(&mut self) {
        self.names.clear();
    }

    pub(super) fn number(&mut self, at: Stand, name: &Arc<[u8]>) -> u64 {
        let names = self.names.entry(at).or_default();
        if let Some((number, _)) = names.get(&**name) {
            return *number;
        }
        self.given += 1;
        names.insert(Arc::clone(name), (self.given, 0));
        self.given
    }

    pub(super) fn find(&self, at: Stand, name: &[u8]) -> Option<u64> {
        self.names
            .get(&at)
            .and_then(|names| names.get(name))
            .map(|(number, _)| *number)
    }

    pub(super) fn held(&self, at: Stand, name: &[u8]) -> Option<&Arc<[u8]>> {
        self.names
            .get(&at)
            .and_then(|names| names.get_key_value(name))
            .map(|(held, _)| held)
    }

    pub(super) fn filed(&mut self, at: Stand, name: &[u8]) {
        if let Some((_, filed)) = self
            .names
            .get_mut(&at)
            .and_then(|names| names.get_mut(name))
        {
            *filed += 1;
        }
    }

    pub(super) fn unfiled(&mut self, at: Stand, name: &[u8]) {
        let Some(names) = self.names.get_mut(&at) else {
            return;
        };
        if let Some((_, filed)) = names.get_mut(name) {
            *filed = filed.saturating_sub(1);
            if *filed == 0 {
                names.remove(name);
            }
        }
    }
}

/// docs/spec/fields/held.yaml, Jumped
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stance {
    Free,
    Put,
    Sums,
    Reads,
    Mixed,
}

#[derive(Clone, Debug)]
pub(super) enum Lookup {
    Name(Arc<[u8]>, Touch),
    Scan,
    Item(ItemId),
}

impl Lookup {
    pub(super) const fn decode(doc: &Doc) -> Option<Self> {
        match doc {
            Doc::Scan => Some(Self::Scan),
            Doc::Item(id) => Some(Self::Item(*id)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Wrote {
    key: u64,
    item: i64,
    stamp: u64,
    author: u32,
    tie: u64,
    rank: i64,
    place: u32,
    counter: i64,
}

const _: () = assert!(size_of::<Wrote>() == 56);
const _: () = assert!(value::Limits::DOCUMENT_BYTES < 1 << (u64::BITS - WRITER_BITS));

impl Wrote {
    fn new(at: usize, (who, item): ItemKey, (stamp, author, tie, rank): Rank, dot: Dot) -> Self {
        Self {
            key: (u64::try_from(at).unwrap_or(u64::MAX) << WRITER_BITS) | who,
            item,
            stamp,
            author,
            tie,
            rank,
            place: placed(dot.place),
            counter: dot.counter,
        }
    }

    fn at(&self) -> usize {
        usize::try_from(self.key >> WRITER_BITS).unwrap_or_default()
    }

    const fn item(&self) -> ItemKey {
        (self.key & ((1 << WRITER_BITS) - 1), self.item)
    }

    const fn rank(&self) -> Rank {
        (self.stamp, self.author, self.tie, self.rank)
    }

    const fn dot(&self) -> Dot {
        Dot {
            place: place(self.place),
            counter: self.counter,
        }
    }
}

#[derive(Default)]
pub(super) struct Fine {
    names: Numbered,
    touches: BTreeSet<(NameKey, Rank, Dot)>,
    scans: FxHashMap<usize, Readers>,
    items: BTreeSet<Wrote>,
    all: FxHashMap<usize, Readers>,
}

impl Fine {
    pub(super) fn clear(&mut self) {
        self.names.clear();
        self.touches.clear();
        self.scans.clear();
        self.items.clear();
        self.all.clear();
    }

    pub(super) fn held(&self, at: usize, name: &[u8]) -> Option<&Arc<[u8]>> {
        self.names.held((at, false), name)
    }

    /// Every item `id` renames put as the item it renames (docs/spec/sync/peers.yaml, Indexed);
    /// answers the items it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let mut walked = 0;
        let mut last = None;
        let mut moved = Vec::new();
        for wrote in &self.items {
            let (at, item) = (wrote.at(), wrote.item());
            if last != Some((at, item)) {
                walked += 1;
                last = Some((at, item));
            }
            if let Some(now) = id(item_id(item)) {
                moved.push((*wrote, item_key(&now)));
            }
        }
        for (was, now) in moved {
            self.items.remove(&was);
            self.items
                .insert(Wrote::new(was.at(), now, was.rank(), was.dot()));
        }
        walked
    }

    pub(super) fn file(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Lookup) {
        match doc {
            Lookup::Name(name, touch) => {
                let number = self.names.number((at, false), name);
                if self.touches.insert(((number, touched(*touch)), rank, dot)) {
                    self.names.filed((at, false), name);
                }
            }
            Lookup::Scan => {
                self.scans.entry(at).or_default().insert((rank, dot));
            }
            Lookup::Item(id) => {
                self.items.insert(Wrote::new(at, item_key(id), rank, dot));
                return;
            }
        }
        self.all.entry(at).or_default().insert((rank, dot));
    }

    pub(super) fn unfile(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Lookup) {
        match doc {
            Lookup::Name(name, touch) => {
                if let Some(number) = self.names.find((at, false), name)
                    && self.touches.remove(&((number, touched(*touch)), rank, dot))
                {
                    self.names.unfiled((at, false), name);
                }
            }
            Lookup::Scan => {
                if let Some(scans) = self.scans.get_mut(&at) {
                    scans.remove(&(rank, dot));
                }
            }
            Lookup::Item(id) => {
                self.items.remove(&Wrote::new(at, item_key(id), rank, dot));
                return;
            }
        }
        if let Some(all) = self.all.get_mut(&at) {
            all.remove(&(rank, dot));
        }
    }

    fn entries(&self, at: usize, id: &ItemId) -> std::collections::btree_set::Range<'_, Wrote> {
        let item = item_key(id);
        self.items.range(
            Wrote::new(at, item, FIRST_RANK, FIRST_DOT)..=Wrote::new(at, item, LAST_RANK, LAST_DOT),
        )
    }

    pub(super) fn writers(&self, at: usize, id: &ItemId) -> impl Iterator<Item = (Rank, Dot)> + '_ {
        self.entries(at, id)
            .map(|wrote| (wrote.rank(), wrote.dot()))
    }

    pub(super) fn wrote_entry(&self, at: usize, id: &ItemId, (rank, dot): (Rank, Dot)) -> bool {
        self.items
            .contains(&Wrote::new(at, item_key(id), rank, dot))
    }

    pub(super) fn written_above(&self, at: usize, id: &ItemId, rank: Rank) -> bool {
        self.entries(at, id)
            .next_back()
            .is_some_and(|wrote| wrote.rank() > rank)
    }

    pub(super) fn written(&self, at: usize, id: ItemId, rank: Rank) -> bool {
        self.entries(at, &id)
            .next()
            .is_some_and(|wrote| wrote.rank() < rank)
    }

    fn named(&self, at: usize, name: &[u8]) -> Option<u64> {
        self.names.find((at, false), name)
    }

    fn touching(
        &self,
        number: u64,
        touch: Touch,
    ) -> std::collections::btree_set::Range<'_, (NameKey, Rank, Dot)> {
        let key = (number, touched(touch));
        self.touches
            .range((key, FIRST_RANK, FIRST_DOT)..=(key, LAST_RANK, LAST_DOT))
    }

    fn first(&self, number: u64, touch: Touch) -> Option<Rank> {
        self.touching(number, touch)
            .next()
            .map(|(_, rank, _)| *rank)
    }

    fn last(&self, number: u64, touch: Touch) -> Option<(Rank, Dot)> {
        self.touching(number, touch)
            .next_back()
            .map(|(_, rank, dot)| (*rank, *dot))
    }

    pub(super) fn touchers(&self, at: usize, name: &[u8]) -> impl Iterator<Item = Dot> + '_ {
        self.named(at, name).into_iter().flat_map(move |number| {
            [Touch::Put, Touch::Sum, Touch::Read]
                .into_iter()
                .flat_map(move |touch| self.touching(number, touch).map(|(_, _, dot)| *dot))
        })
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    pub(super) fn strippers_above(&self, at: usize, rank: Rank) -> impl Iterator<Item = Dot> + '_ {
        self.scans.get(&at).into_iter().flat_map(move |scans| {
            scans
                .range((rank, LAST_DOT)..)
                .filter(move |(held, _)| *held > rank)
                .map(|(_, dot)| *dot)
        })
    }

    pub(super) fn read(&self, at: usize, name: &[u8]) -> bool {
        self.named(at, name).is_some() || self.scans.get(&at).is_some_and(|scans| !scans.is_empty())
    }

    pub(super) fn whole(&self, at: usize) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
    }

    pub(super) fn shadowed(&self, at: usize, name: &[u8], rank: Rank) -> bool {
        self.named(at, name)
            .and_then(|named| self.last(named, Touch::Put))
            .is_some_and(|(held, _)| held > rank)
    }

    pub(super) fn last_put(&self, at: usize, name: &[u8]) -> Option<Dot> {
        self.named(at, name)
            .and_then(|named| self.last(named, Touch::Put))
            .map(|(_, dot)| dot)
    }

    pub(super) fn standing(&self, at: usize, name: &[u8]) -> Stance {
        let Some(named) = self.named(at, name) else {
            return Stance::Free;
        };
        match (
            self.first(named, Touch::Put).is_none(),
            self.first(named, Touch::Sum).is_none(),
            self.first(named, Touch::Read).is_none(),
        ) {
            (false, _, _) => Stance::Put,
            (true, false, true) => Stance::Sums,
            (true, true, false) => Stance::Reads,
            (true, false, false) => Stance::Mixed,
            (true, true, true) => Stance::Free,
        }
    }

    pub(super) fn sums(&self, at: usize, name: &[u8]) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
            && self.named(at, name).is_none_or(|named| {
                self.first(named, Touch::Put).is_none() && self.first(named, Touch::Read).is_none()
            })
    }

    /// docs/spec/fields/held.yaml, Jumped
    pub(super) fn disagrees(&self, at: usize, rank: Rank, doc: &Lookup) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        match doc {
            Lookup::Scan => below(self.all.get(&at)),
            Lookup::Name(name, touch) => self.disagrees_name(at, rank, name, *touch),
            Lookup::Item(_) => false,
        }
    }

    pub(super) fn disagrees_name(&self, at: usize, rank: Rank, name: &[u8], touch: Touch) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        let named = self.named(at, name);
        if named
            .and_then(|named| self.last(named, Touch::Put))
            .is_some_and(|(held, _)| held > rank)
        {
            return false;
        }
        if below(self.scans.get(&at)) {
            return true;
        }
        let Some(named) = named else {
            return false;
        };
        let under = |touch| self.first(named, touch).is_some_and(|held| held < rank);
        match touch {
            Touch::Sum => under(Touch::Put) || under(Touch::Read),
            Touch::Put | Touch::Read => {
                under(Touch::Put) || under(Touch::Sum) || under(Touch::Read)
            }
        }
    }
}
