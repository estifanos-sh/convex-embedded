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
use super::readers::{FIRST_DOT, FIRST_RANK};
use super::record::{Dot, Place};

type Readers = BTreeSet<(Rank, Dot)>;

/// An item's id as the ordered sets key it: its minter and its writer's kind and number, then its
/// counter. Every id has one key and every key one id.
pub(super) type ItemKey = (u64, i64);

const MINTED: u64 = 1 << 33;
const NAMED: u64 = 1 << 32;
const LAST_RANK: Rank = (u64::MAX, u32::MAX, i64::MAX);
const LAST_DOT: Dot = Dot {
    place: Place::Member(u32::MAX),
    counter: i64::MAX,
};

pub(super) fn item_key(id: &ItemId) -> ItemKey {
    let who = match id.author.who {
        Who::Index(index) => u64::from(index),
        Who::Named(place) => NAMED | u64::from(place),
    };
    let minter = if id.author.minter == Minter::Deployment {
        MINTED
    } else {
        0
    };
    (minter | who, id.counter)
}

fn item_id((who, counter): ItemKey) -> ItemId {
    let number = u32::try_from(who & u64::from(u32::MAX)).unwrap_or_default();
    ItemId {
        author: Author {
            who: if who & NAMED == 0 {
                Who::Index(number)
            } else {
                Who::Named(number)
            },
            minter: if who & MINTED == 0 {
                Minter::Device
            } else {
                Minter::Deployment
            },
        },
        counter,
    }
}

#[derive(Default)]
struct Named {
    puts: Readers,
    sums: Readers,
    reads: Readers,
}

/// How the pending records stand on one name, which decides what a head change to it does to the
/// view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Standing {
    /// No pending record touched it: the view shows the head's.
    Free,
    /// A pending record overwrites it: the view shows what the last leaves, whatever the head
    /// holds.
    Put,
    /// Pending records only add to it: the view shows the head's sum and theirs.
    Sums,
    /// Pending records only read it to decide: the view shows the head's entry when it stands.
    Reads,
    /// Pending records add to it and read it.
    Mixed,
}

/// A read this index keeps, of a keyed container.
#[derive(Clone, Debug)]
pub(super) enum Reading {
    Name(Arc<[u8]>, Touch),
    Scan,
    Item(ItemId),
}

impl Reading {
    /// The read a document names, when this index keeps it.
    pub(super) const fn decode(doc: &Doc) -> Option<Self> {
        match doc {
            Doc::Scan => Some(Self::Scan),
            Doc::Item(id) => Some(Self::Item(*id)),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Fine {
    names: FxHashMap<usize, FxHashMap<Arc<[u8]>, Named>>,
    /// The records that stripped a prefix, by container.
    scans: FxHashMap<usize, Readers>,
    /// The records that wrote an item's entry: one ordered set of `(container, item, rank,
    /// record)`, so an item's writers are one range of it and a writer costs one entry, not a set
    /// of its own.
    items: BTreeSet<(usize, ItemKey, Rank, Dot)>,
    /// Every record that read a name or a prefix, by container.
    all: FxHashMap<usize, Readers>,
}

impl Fine {
    pub(super) fn clear(&mut self) {
        self.names.clear();
        self.scans.clear();
        self.items.clear();
        self.all.clear();
    }

    /// `name` of container `at` as this index keeps it, shared with every record that touched it
    /// before, kept once.
    pub(super) fn shared(&mut self, at: usize, name: &Arc<[u8]>) -> Arc<[u8]> {
        let names = self.names.entry(at).or_default();
        if let Some((held, _)) = names.get_key_value(&**name) {
            Arc::clone(held)
        } else {
            names.insert(Arc::clone(name), Named::default());
            Arc::clone(name)
        }
    }

    /// Every item `id` renames put as the item it renames (docs/spec/sync/peers.yaml, Indexed);
    /// answers the items it walked.
    pub(super) fn renamed(&mut self, id: &dyn Fn(ItemId) -> Option<ItemId>) -> usize {
        let mut walked = 0;
        let mut last = None;
        let mut moved = Vec::new();
        for &(at, item, rank, dot) in &self.items {
            if last != Some((at, item)) {
                walked += 1;
                last = Some((at, item));
            }
            if let Some(now) = id(item_id(item)) {
                moved.push(((at, item, rank, dot), item_key(&now)));
            }
        }
        for (was, now) in moved {
            self.items.remove(&was);
            self.items.insert((was.0, now, was.2, was.3));
        }
        walked
    }

    pub(super) fn file(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Reading) {
        match doc {
            Reading::Name(name, touch) => {
                let named = self
                    .names
                    .entry(at)
                    .or_default()
                    .entry(Arc::clone(name))
                    .or_default();
                match touch {
                    Touch::Put => named.puts.insert((rank, dot)),
                    Touch::Sum => named.sums.insert((rank, dot)),
                    Touch::Read => named.reads.insert((rank, dot)),
                };
            }
            Reading::Scan => {
                self.scans.entry(at).or_default().insert((rank, dot));
            }
            Reading::Item(id) => {
                self.items.insert((at, item_key(id), rank, dot));
                return;
            }
        }
        self.all.entry(at).or_default().insert((rank, dot));
    }

    pub(super) fn unfile(&mut self, rank: Rank, dot: Dot, at: usize, doc: &Reading) {
        match doc {
            Reading::Name(name, touch) => {
                if let Some(names) = self.names.get_mut(&at) {
                    if let Some(named) = names.get_mut(&**name) {
                        match touch {
                            Touch::Put => named.puts.remove(&(rank, dot)),
                            Touch::Sum => named.sums.remove(&(rank, dot)),
                            Touch::Read => named.reads.remove(&(rank, dot)),
                        };
                        if named.puts.is_empty() && named.sums.is_empty() && named.reads.is_empty()
                        {
                            names.remove(&**name);
                        }
                    }
                    if names.is_empty() {
                        self.names.remove(&at);
                    }
                }
            }
            Reading::Scan => {
                if let Some(scans) = self.scans.get_mut(&at) {
                    scans.remove(&(rank, dot));
                }
            }
            Reading::Item(id) => {
                self.items.remove(&(at, item_key(id), rank, dot));
                return;
            }
        }
        if let Some(all) = self.all.get_mut(&at) {
            all.remove(&(rank, dot));
        }
    }

    fn entries(
        &self,
        at: usize,
        id: &ItemId,
    ) -> std::collections::btree_set::Range<'_, (usize, ItemKey, Rank, Dot)> {
        let item = item_key(id);
        self.items
            .range((at, item, FIRST_RANK, FIRST_DOT)..=(at, item, LAST_RANK, LAST_DOT))
    }

    /// The pending records that wrote `id`'s entry in container `at`, least rank first.
    pub(super) fn writers(&self, at: usize, id: &ItemId) -> impl Iterator<Item = (Rank, Dot)> + '_ {
        self.entries(at, id).map(|&(_, _, rank, dot)| (rank, dot))
    }

    /// Whether pending record `ranked` wrote item `id`'s entry in container `at`.
    pub(super) fn wrote_entry(&self, at: usize, id: &ItemId, (rank, dot): (Rank, Dot)) -> bool {
        self.items.contains(&(at, item_key(id), rank, dot))
    }

    /// Whether a pending record above `rank` wrote item `id`'s entry in container `at`.
    pub(super) fn written_above(&self, at: usize, id: &ItemId, rank: Rank) -> bool {
        self.entries(at, id)
            .next_back()
            .is_some_and(|(_, _, held, _)| *held > rank)
    }

    pub(super) fn written(&self, at: usize, id: ItemId, rank: Rank) -> bool {
        self.entries(at, &id)
            .next()
            .is_some_and(|(_, _, held, _)| *held < rank)
    }

    fn named(&self, at: usize, name: &[u8]) -> Option<&Named> {
        self.names.get(&at).and_then(|names| names.get(name))
    }

    /// Whether a pending record read `name` in container `at`, or stripped a prefix there.
    pub(super) fn read(&self, at: usize, name: &[u8]) -> bool {
        self.named(at, name).is_some() || self.scans.get(&at).is_some_and(|scans| !scans.is_empty())
    }

    /// Whether no pending record stripped a prefix in container `at`.
    pub(super) fn whole(&self, at: usize) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
    }

    /// Whether a pending record above `rank` overwrites `name` in container `at`, so what ranks
    /// below it never shows.
    pub(super) fn shadowed(&self, at: usize, name: &[u8], rank: Rank) -> bool {
        self.named(at, name)
            .and_then(|named| named.puts.last())
            .is_some_and(|(held, _)| *held > rank)
    }

    /// The pending record ranked last of those whose fold overwrote `name` in container `at`.
    pub(super) fn last_put(&self, at: usize, name: &[u8]) -> Option<Dot> {
        self.named(at, name)
            .and_then(|named| named.puts.last())
            .map(|(_, dot)| *dot)
    }

    /// How the pending records stand on `name` in container `at`.
    pub(super) fn standing(&self, at: usize, name: &[u8]) -> Standing {
        let Some(named) = self.named(at, name) else {
            return Standing::Free;
        };
        match (
            named.puts.is_empty(),
            named.sums.is_empty(),
            named.reads.is_empty(),
        ) {
            (false, _, _) => Standing::Put,
            (true, false, true) => Standing::Sums,
            (true, true, false) => Standing::Reads,
            (true, false, false) => Standing::Mixed,
            (true, true, true) => Standing::Free,
        }
    }

    /// Whether every pending record that read `name` in container `at` only added to it.
    pub(super) fn sums(&self, at: usize, name: &[u8]) -> bool {
        self.scans.get(&at).is_none_or(Readers::is_empty)
            && self
                .named(at, name)
                .is_none_or(|named| named.puts.is_empty() && named.reads.is_empty())
    }

    /// Whether a pending record below `rank` read what a record landed at `rank` touched in a
    /// way the two do not commute in: two adds commute, and a record above `rank` that overwrites
    /// the name leaves what the pending records below it did to it unseen.
    pub(super) fn disagrees(&self, at: usize, rank: Rank, doc: &Reading) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        match doc {
            Reading::Scan => below(self.all.get(&at)),
            Reading::Name(name, touch) => self.disagrees_name(at, rank, name, *touch),
            Reading::Item(_) => false,
        }
    }

    /// [`Fine::disagrees`] of `name`, as a record landed at `rank` touched it.
    pub(super) fn disagrees_name(&self, at: usize, rank: Rank, name: &[u8], touch: Touch) -> bool {
        let below = |set: Option<&Readers>| {
            set.and_then(Readers::first)
                .is_some_and(|(held, _)| *held < rank)
        };
        let named = self.named(at, name);
        if named
            .and_then(|named| named.puts.last())
            .is_some_and(|(held, _)| *held > rank)
        {
            return false;
        }
        if below(self.scans.get(&at)) {
            return true;
        }
        let Some(named) = named else {
            return false;
        };
        match touch {
            Touch::Sum => below(Some(&named.puts)) || below(Some(&named.reads)),
            Touch::Put | Touch::Read => {
                below(Some(&named.puts)) || below(Some(&named.sums)) || below(Some(&named.reads))
            }
        }
    }
}
