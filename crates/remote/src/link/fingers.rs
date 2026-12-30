//! docs/spec/sync/peers.yaml, Fingers, Seated

use std::collections::{BTreeMap, BTreeSet};

use value::{Domain, Hasher};

use super::Key;

/// docs/spec/sync/peers.yaml, Fingers
const BITS: usize = 256;

/// docs/spec/sync/peers.yaml, Fingers
pub struct Seat {
    pub root: Key,
    pub admitted: Key,
    pub devices: Vec<Key>,
}

fn place(room: &Key, seat: &Seat) -> Key {
    let mut hasher = Hasher::new(Domain::ROOM_RING);
    hasher.fixed(room).fixed(&seat.root).fixed(&seat.admitted);
    hasher.finish()
}

/// docs/spec/sync/peers.yaml, Fingers
fn ahead(place: &Key, bit: usize) -> Key {
    let mut out = *place;
    let mut carry = 1_u16 << (bit % 8);
    for at in (0..=31 - bit / 8).rev() {
        let sum = u16::from(out[at]) + carry;
        out[at] = sum.to_le_bytes()[0];
        carry = sum >> 8;
        if carry == 0 {
            break;
        }
    }
    out
}

/// docs/spec/sync/peers.yaml, Fingers
fn behind(place: &Key, bit: usize) -> Key {
    let mut out = *place;
    let mut borrow = 1_u16 << (bit % 8);
    for at in (0..=31 - bit / 8).rev() {
        let byte = u16::from(out[at]);
        if byte >= borrow {
            out[at] = (byte - borrow).to_le_bytes()[0];
            break;
        }
        out[at] = (byte + 256 - borrow).to_le_bytes()[0];
        borrow = 1;
    }
    out
}

/// docs/spec/sync/peers.yaml, Seated
pub type Node = (Key, Key);

fn ends(nodes: &[(Key, Node)]) -> impl Iterator<Item = Node> + '_ {
    nodes.iter().map(|(_, node)| *node)
}

/// docs/spec/sync/peers.yaml, Fingers
pub struct Ring {
    room: Key,
    /// docs/spec/sync/peers.yaml, Fingers, Seated
    nodes: Vec<(Key, Node)>,
    /// docs/spec/sync/peers.yaml, Fingers
    seats: BTreeMap<Key, (Key, Vec<Key>)>,
}

impl Ring {
    #[must_use]
    pub fn new(room: &Key, seats: &[Seat]) -> Self {
        let mut nodes = Vec::new();
        let mut accounts = BTreeMap::new();
        for seat in seats {
            let place = place(room, seat);
            for device in &seat.devices {
                nodes.push((place, (seat.root, *device)));
            }
            accounts.insert(seat.root, (place, seat.devices.clone()));
        }
        nodes.sort_unstable();
        Self {
            room: *room,
            nodes,
            seats: accounts,
        }
    }

    fn before(&self, place: &Key) -> usize {
        self.nodes.partition_point(|(held, _)| held < place)
    }

    fn through(&self, place: &Key) -> usize {
        self.nodes.partition_point(|(held, _)| held <= place)
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn insert(&mut self, seat: &Seat) {
        if self.seats.contains_key(&seat.root) {
            return;
        }
        let place = place(&self.room, seat);
        for device in &seat.devices {
            let node = (place, (seat.root, *device));
            let at = self.nodes.partition_point(|held| *held < node);
            self.nodes.insert(at, node);
        }
        self.seats.insert(seat.root, (place, seat.devices.clone()));
    }

    /// docs/spec/sync/peers.yaml, Fingers, Seated
    pub fn remove(&mut self, root: &Key) {
        let taken = self
            .seats
            .remove(root)
            .map_or(0..0, |(place, _)| self.before(&place)..self.through(&place));
        self.nodes.drain(taken);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    #[must_use]
    pub fn fingers(&self, end: &Node) -> BTreeSet<Node> {
        let mut fingers = BTreeSet::new();
        let Some((place, at)) = self
            .seats
            .get(&end.0)
            .and_then(|(place, _)| Some((place, self.nodes.binary_search(&(*place, *end)).ok()?)))
        else {
            return fingers;
        };
        let length = self.nodes.len();
        if let Some((_, next)) = self.nodes.get((at + 1) % length)
            && next != end
        {
            fingers.insert(*next);
        }
        for bit in 0..BITS {
            let first = self.before(&ahead(place, bit)) % length;
            if let Some((held, far)) = self.nodes.get(first)
                && held != place
            {
                fingers.insert(*far);
            }
        }
        fingers
    }

    /// docs/spec/sync/peers.yaml, Fingers
    fn moved(&self, root: &Key) -> BTreeSet<Node> {
        let mut moved = BTreeSet::new();
        let Some((place, devices)) = self.seats.get(root) else {
            return moved;
        };
        moved.extend(devices.iter().map(|device| (*root, *device)));
        let length = self.nodes.len();
        let first = self.before(place);
        if length == 0
            || first == length
            || self.nodes.get(first).map(|(held, _)| held) != Some(place)
        {
            return moved;
        }
        let before = (first + length - 1) % length;
        let Some((previous, node)) = self.nodes.get(before) else {
            return moved;
        };
        if previous == place {
            moved.extend(ends(&self.nodes));
            return moved;
        }
        moved.insert(*node);
        for bit in 0..BITS {
            let (low, high) = (behind(previous, bit), behind(place, bit));
            let from = self.through(&low);
            let to = self.through(&high);
            if low < high {
                moved.extend(self.nodes.get(from..to).into_iter().flat_map(ends));
            } else {
                moved.extend(self.nodes.get(from..).into_iter().flat_map(ends));
                moved.extend(self.nodes.get(..to).into_iter().flat_map(ends));
            }
        }
        moved
    }
}

fn join(sides: &mut BTreeMap<Node, BTreeSet<Node>>, a: &Node, b: &Node) -> bool {
    sides.entry(*a).or_default().insert(*b) && sides.entry(*b).or_default().insert(*a)
}

fn part(sides: &mut BTreeMap<Node, BTreeSet<Node>>, a: &Node, b: &Node) -> bool {
    let mut gone = false;
    for (from, to) in [(a, b), (b, a)] {
        if let Some(near) = sides.get_mut(from) {
            gone |= near.remove(to);
            if near.is_empty() {
                sides.remove(from);
            }
        }
    }
    gone
}

/// docs/spec/sync/peers.yaml, Fingers
pub struct Overlay {
    ring: Ring,
    links: BTreeMap<Node, BTreeSet<Node>>,
    /// docs/spec/sync/peers.yaml, Fingers
    out: BTreeMap<Node, BTreeSet<Node>>,
}

impl Overlay {
    #[must_use]
    pub fn new(room: Key, seats: &[Seat]) -> Self {
        let ring = Ring::new(&room, seats);
        let ends: BTreeSet<Node> = ends(&ring.nodes).collect();
        let mut overlay = Self {
            ring,
            links: BTreeMap::new(),
            out: BTreeMap::new(),
        };
        overlay.refinger(&ends);
        overlay
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn seat(&mut self, seats: &[Seat]) {
        let named: BTreeMap<&Key, &Seat> = seats.iter().map(|seat| (&seat.root, seat)).collect();
        let gone: Vec<Key> = self
            .ring
            .seats
            .iter()
            .filter(|(root, (held, devices))| {
                named.get(root).is_none_or(|seat| {
                    seat.devices != *devices || place(&self.ring.room, seat) != *held
                })
            })
            .map(|(root, _)| *root)
            .collect();
        for root in &gone {
            self.removed(root);
        }
        for seat in seats {
            self.admitted(seat);
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn admitted(&mut self, seat: &Seat) {
        if self.ring.seats.contains_key(&seat.root) {
            return;
        }
        self.ring.insert(seat);
        let ends = self.ring.moved(&seat.root);
        self.refinger(&ends);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn removed(&mut self, root: &Key) {
        let ends = self.ring.moved(root);
        self.ring.remove(root);
        self.refinger(&ends);
    }

    fn fingered(&self, from: &Node, to: &Node) -> bool {
        self.out
            .get(from)
            .is_some_and(|fingers| fingers.contains(to))
    }

    fn linked(&self, a: &Node, b: &Node) -> bool {
        self.fingered(a, b) || self.fingered(b, a)
    }

    /// docs/spec/sync/peers.yaml, Fingers
    fn refinger(&mut self, ends: &BTreeSet<Node>) {
        let fresh: Vec<(Node, BTreeSet<Node>)> = ends
            .iter()
            .map(|end| (*end, self.ring.fingers(end)))
            .collect();
        let mut touched: BTreeMap<(Node, Node), bool> = BTreeMap::new();
        for (end, fingers) in &fresh {
            let held = self.out.get(end);
            let changed = fingers
                .iter()
                .filter(|far| held.is_none_or(|held| !held.contains(*far)))
                .chain(
                    held.into_iter()
                        .flatten()
                        .filter(|far| !fingers.contains(*far)),
                );
            for far in changed {
                let link = if end <= far {
                    (*end, *far)
                } else {
                    (*far, *end)
                };
                touched
                    .entry(link)
                    .or_insert_with(|| self.linked(&link.0, &link.1));
            }
        }
        for (end, fingers) in fresh {
            if fingers.is_empty() {
                self.out.remove(&end);
            } else {
                self.out.insert(end, fingers);
            }
        }
        let mut leaving = Vec::new();
        for ((a, b), before) in touched {
            match (before, self.linked(&a, &b)) {
                (false, true) if a != b => {
                    join(&mut self.links, &a, &b);
                }
                (true, false) => leaving.push((a, b)),
                _ => {}
            }
        }
        for (a, b) in &leaving {
            part(&mut self.links, a, b);
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    #[must_use]
    pub fn links(&self, end: &Node) -> Vec<Node> {
        self.links
            .get(end)
            .map_or_else(Vec::new, |near| near.iter().copied().collect())
    }
}

/// docs/spec/sync/peers.yaml, Fingers
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub author: u64,
    pub turn: u32,
}

/// docs/spec/sync/peers.yaml, Observed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub held: u32,
    pub heard: u32,
    pub via: Option<u32>,
}

impl Route {
    /// docs/spec/sync/peers.yaml, Fingers
    pub fn placed(&mut self, turn: u32, via: Option<u32>) {
        self.via = self.via.or(via);
        let next = turn.saturating_add(1);
        self.held = self.held.max(next);
        self.heard = self.heard.max(next);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn heard(&mut self, link: u32, turn: u32) -> Option<u32> {
        self.heard = self.heard.max(turn.saturating_add(1));
        if turn < self.held || self.via == Some(link) {
            return None;
        }
        self.via = Some(link);
        Some(self.held)
    }
}
