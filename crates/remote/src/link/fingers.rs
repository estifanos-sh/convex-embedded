//! docs/spec/sync/peers.yaml, Fingers: a room's overlay. Each account sits on the room's ring at
//! `digest(room, root, admitting entry)` under `sync/room-ring`, its devices adjacent, and each end
//! links to its ring successor and, Chord's way, to the first account at or past its place plus
//! 2^i in the ring's hash space for each bit i, so a membership change moves the fingers of the
//! ends whose targets fall in the gap it opens or closes, a logarithm of them in expectation, and
//! the successor links alone make a cycle no single account cuts. Tree runs over these links; a
//! link that is not the far end's upstream for an author carries the author's head, and a head
//! past what the upstream delivered moves the upstream to the link that sent it, so a withholder is
//! routed around on evidence, never on a clock. The witness steps through the room's accounts on
//! the end's own session events, so any coalition is passed within as many events as the room has
//! accounts.

use std::collections::{BTreeMap, BTreeSet};

use value::{Domain, Hasher};

use super::tree::{Forest, Key};

/// A head as a link carries it: the room author (account place, device place) and turn, 12 bytes.
pub const HEAD: usize = 12;

/// The ring's hash space, `2^BITS` places: a place is a 32-byte digest read big-endian.
const BITS: usize = 256;

/// A room member account as the end's verified logs give it: its root, the digest of the
/// audience-log entry that admitted it, and its devices.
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

/// `place + 2^bit` around the ring.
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

/// `place - 2^bit` around the ring.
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

/// The room's devices in their accounts' ring order, each account's devices adjacent in key order.
/// A membership change moves one account's devices in or out, found by a binary search on the
/// ring's places, never a rebuild (docs/spec/sync/peers.yaml, Fingers).
pub struct Ring {
    room: Key,
    devices: Vec<Key>,
    /// Each device's account's place, beside it in `devices`.
    places: Vec<Key>,
    /// Each device's account's place, by device.
    of: BTreeMap<Key, Key>,
    /// Each account's place and devices, by root.
    seats: BTreeMap<Key, (Key, Vec<Key>)>,
}

impl Ring {
    #[must_use]
    pub fn new(room: &Key, seats: &[Seat]) -> Self {
        let mut ring: Vec<(Key, Key)> = Vec::new();
        let mut of = BTreeMap::new();
        let mut accounts = BTreeMap::new();
        for seat in seats {
            let place = place(room, seat);
            for device in &seat.devices {
                ring.push((place, *device));
                of.insert(*device, place);
            }
            accounts.insert(seat.root, (place, seat.devices.clone()));
        }
        ring.sort_unstable();
        let (places, devices) = ring.into_iter().unzip();
        Self {
            room: *room,
            devices,
            places,
            of,
            seats: accounts,
        }
    }

    /// Where `(place, device)` stands in the ring's order, or would.
    fn index(&self, place: &Key, device: &Key) -> usize {
        let (mut low, mut high) = (0, self.devices.len());
        while low < high {
            let middle = low + (high - low) / 2;
            if (&self.places[middle], &self.devices[middle]) < (place, device) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    /// The account `seat` joined the room: its devices take their places on the ring.
    pub fn insert(&mut self, seat: &Seat) {
        if self.seats.contains_key(&seat.root) {
            return;
        }
        let place = place(&self.room, seat);
        for device in &seat.devices {
            let at = self.index(&place, device);
            self.devices.insert(at, *device);
            self.places.insert(at, place);
            self.of.insert(*device, place);
        }
        self.seats.insert(seat.root, (place, seat.devices.clone()));
    }

    /// The account `root` left the room: its devices leave the ring, and are answered.
    pub fn remove(&mut self, root: &Key) -> Vec<Key> {
        let (_, devices) = self.seats.remove(root).unwrap_or_default();
        for device in &devices {
            if let Some(place) = self.of.remove(device) {
                let at = self.index(&place, device);
                self.devices.remove(at);
                self.places.remove(at);
            }
        }
        devices
    }

    /// The members `end` links to: its ring successor, and for each bit i the first device of the
    /// first account at or past its place plus 2^i, its own account's never; none for a key the
    /// ring does not hold.
    #[must_use]
    pub fn fingers(&self, end: &Key) -> BTreeSet<Key> {
        let mut fingers = BTreeSet::new();
        let Some(place) = self.of.get(end) else {
            return fingers;
        };
        let length = self.devices.len();
        let at = self.index(place, end);
        if let Some(next) = self.devices.get((at + 1) % length)
            && next != end
        {
            fingers.insert(*next);
        }
        for bit in 0..BITS {
            let target = ahead(place, bit);
            let first = self.places.partition_point(|held| *held < target) % length;
            if self.places.get(first) != Some(place)
                && let Some(far) = self.devices.get(first)
            {
                fingers.insert(*far);
            }
        }
        fingers
    }

    /// The ends whose fingers the account `root` moves by joining or leaving, while the ring holds
    /// it: its own devices, the device before them on the ring, and each end whose place plus 2^i
    /// falls in the gap from the account before it to its place, the targets whose successor it
    /// is. The gap holds one account in expectation, so the ends are a logarithm of the accounts.
    fn moved(&self, root: &Key) -> BTreeSet<Key> {
        let mut ends = BTreeSet::new();
        let Some((place, devices)) = self.seats.get(root) else {
            return ends;
        };
        ends.extend(devices);
        let length = self.devices.len();
        let first = self.places.partition_point(|held| held < place);
        if length == 0 || first == length || self.places.get(first) != Some(place) {
            return ends;
        }
        let before = (first + length - 1) % length;
        let Some(previous) = self.places.get(before) else {
            return ends;
        };
        if previous == place {
            ends.extend(&self.devices);
            return ends;
        }
        ends.extend(self.devices.get(before));
        for bit in 0..BITS {
            let (low, high) = (behind(previous, bit), behind(place, bit));
            let from = self.places.partition_point(|held| *held <= low);
            let to = self.places.partition_point(|held| *held <= high);
            if low < high {
                ends.extend(self.devices.get(from..to).into_iter().flatten());
            } else {
                ends.extend(self.devices.get(from..).into_iter().flatten());
                ends.extend(self.devices.get(..to).into_iter().flatten());
            }
        }
        ends
    }

    #[must_use]
    pub fn devices(&self) -> &[Key] {
        &self.devices
    }
}

/// A room's finger links and the forest Tree keeps over them, as every end of one link set
/// computes it (docs/spec/sync/peers.yaml, Tree).
pub struct Overlay {
    ring: Ring,
    forest: Forest,
    /// Each end's own fingers; a link is in the set while either end fingers the other.
    out: BTreeMap<Key, BTreeSet<Key>>,
}

impl Overlay {
    #[must_use]
    pub fn new(room: Key, seats: &[Seat]) -> Self {
        let ring = Ring::new(&room, seats);
        let ends: BTreeSet<Key> = ring.devices().iter().copied().collect();
        let mut overlay = Self {
            ring,
            forest: Forest::room(room),
            out: BTreeMap::new(),
        };
        overlay.refinger(&ends);
        overlay
    }

    #[must_use]
    pub const fn ring(&self) -> &Ring {
        &self.ring
    }

    /// The verified logs name `seats` now: each account they no longer name, or name with other
    /// devices, leaves, and each they newly name joins, the rest kept.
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

    /// The account `seat` joined the room: its devices take their places, and each finger link
    /// the ring moved joins or leaves Tree's forest, the rest kept.
    pub fn admitted(&mut self, seat: &Seat) {
        if self.ring.seats.contains_key(&seat.root) {
            return;
        }
        self.ring.insert(seat);
        let ends = self.ring.moved(&seat.root);
        self.refinger(&ends);
    }

    /// The account `root` left the room: its devices' links leave Tree's forest, and each finger
    /// link the ring moved joins or leaves it.
    pub fn removed(&mut self, root: &Key) {
        let ends = self.ring.moved(root);
        self.ring.remove(root);
        self.refinger(&ends);
    }

    fn fingered(&self, from: &Key, to: &Key) -> bool {
        self.out
            .get(from)
            .is_some_and(|fingers| fingers.contains(to))
    }

    fn linked(&self, a: &Key, b: &Key) -> bool {
        self.fingered(a, b) || self.fingered(b, a)
    }

    /// Recomputes `ends`' fingers and moves the forest's links to them: the new links join before
    /// the old leave, so a leaving tree link's replacement is already in the set.
    fn refinger(&mut self, ends: &BTreeSet<Key>) {
        let fresh: Vec<(Key, BTreeSet<Key>)> = ends
            .iter()
            .map(|end| (*end, self.ring.fingers(end)))
            .collect();
        let mut touched: BTreeMap<(Key, Key), bool> = BTreeMap::new();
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
                (false, true) => self.forest.insert(&a, &b),
                (true, false) => leaving.push((a, b)),
                _ => {}
            }
        }
        for (a, b) in &leaving {
            self.forest.remove(a, b);
        }
    }

    /// The links `end` holds: its own fingers and those that finger it.
    #[must_use]
    pub fn links(&self, end: &Key) -> Vec<Key> {
        self.forest.near(end)
    }

    /// Whether Tree holds the link `a`-`b`.
    #[must_use]
    pub fn spans(&self, a: &Key, b: &Key) -> bool {
        self.forest.spans(a, b)
    }

    /// Each member `end`'s tree part reaches, with the link `end` takes it from: `end`'s upstream
    /// for that member as an author.
    pub fn upstreams(&mut self, end: &Key) -> BTreeMap<Key, Key> {
        self.forest.hops(end)
    }

    /// The members and links Tree's walks visited.
    #[must_use]
    pub const fn visits(&self) -> u64 {
        self.forest.visits()
    }
}

/// A head: an author's turn that a link's far end does not take from this end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    pub author: u64,
    pub turn: u32,
}

#[derive(Default)]
struct Queue {
    unacked: bool,
    queued: BTreeMap<u64, u32>,
}

/// Each link's heads, coalesced per author with at most one message unacknowledged a link, whose
/// acknowledgement ends the wait.
#[derive(Default)]
pub struct Heads {
    links: BTreeMap<u32, Queue>,
}

impl Heads {
    /// `head`'s frame is durable here and `link` is not its far end's upstream for the author: the
    /// heads to send on `link` now, none while one message there is unacknowledged.
    pub fn durable(&mut self, link: u32, head: Head) -> Option<Vec<Head>> {
        let queue = self.links.entry(link).or_default();
        let turn = queue.queued.entry(head.author).or_insert(head.turn);
        *turn = (*turn).max(head.turn);
        if queue.unacked {
            return None;
        }
        queue.unacked = true;
        Some(Self::drain(queue))
    }

    /// `link` acknowledged its message: the heads queued behind it, sent as the next one.
    pub fn acked(&mut self, link: u32) -> Option<Vec<Head>> {
        let queue = self.links.get_mut(&link)?;
        if queue.queued.is_empty() {
            queue.unacked = false;
            return None;
        }
        Some(Self::drain(queue))
    }

    pub fn closed(&mut self, link: u32) {
        self.links.remove(&link);
    }

    fn drain(queue: &mut Queue) -> Vec<Head> {
        std::mem::take(&mut queue.queued)
            .into_iter()
            .map(|(author, turn)| Head { author, turn })
            .collect()
    }
}

/// An author's route as the `peers` report states it (docs/spec/sync/peers.yaml, Observed): the
/// turns this end holds and the turns a head or `hello` named, each one past the greatest as
/// `hello`'s vector counts them, so an author none of whose turns is held reads 0 and its first
/// frame, turn 0, is past it; and the link it takes the author from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub held: u32,
    pub heard: u32,
    pub via: Option<u32>,
}

/// The upstream an end takes each author from, moved on a head's evidence.
#[derive(Default)]
pub struct Routes {
    authors: BTreeMap<u64, Route>,
    /// Links whose stream opened without the signed header a head of theirs named: a lie costs
    /// only its own link, whose heads are ignored from then.
    ignored: BTreeSet<u32>,
}

/// A move of `author`'s upstream to `link`, which the end takes from `from`, the first turn it
/// does not hold, at once: frames still in flight from the old upstream are skipped as held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    pub author: u64,
    pub link: u32,
    pub from: u32,
}

impl Routes {
    /// Tree chose `link` as `author`'s upstream.
    pub fn chose(&mut self, author: u64, link: Option<u32>) {
        self.authors.entry(author).or_default().via = link;
    }

    /// The end placed `author`'s frame at `turn`.
    pub fn placed(&mut self, author: u64, turn: u32) {
        let route = self.authors.entry(author).or_default();
        let next = turn.saturating_add(1);
        route.held = route.held.max(next);
        route.heard = route.heard.max(next);
    }

    /// A head from `link`: a turn this end does not hold moves the author's upstream there.
    pub fn heard(&mut self, link: u32, head: Head) -> Option<Move> {
        if self.ignored.contains(&link) {
            return None;
        }
        let route = self.authors.entry(head.author).or_default();
        route.heard = route.heard.max(head.turn.saturating_add(1));
        if head.turn < route.held || route.via == Some(link) {
            return None;
        }
        route.via = Some(link);
        Some(Move {
            author: head.author,
            link,
            from: route.held,
        })
    }

    /// The stream a move opened on `link` began without the author's signed header at the head's
    /// turn.
    pub fn lied(&mut self, link: u32) {
        self.ignored.insert(link);
    }

    #[must_use]
    pub fn route(&self, author: u64) -> Option<Route> {
        self.authors.get(&author).copied()
    }
}

/// The witness's cursor through the room's accounts, in an order keyed by a secret of the
/// device's own, so no member can place itself where the cursor never reaches.
pub struct Witness {
    order: Vec<Key>,
    cursor: usize,
    step: Step,
}

/// docs/spec/sync/peers.yaml, Fingers
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Idle,
    Dial { root: Key },
}

impl Witness {
    #[must_use]
    pub fn new(secret: &Key, accounts: &[Key]) -> Self {
        let mut keyed: Vec<(Key, Key)> = accounts
            .iter()
            .map(|root| {
                let mut hasher = Hasher::new(Domain::ROOM_WITNESS);
                hasher.fixed(secret).fixed(root);
                (hasher.finish(), *root)
            })
            .collect();
        keyed.sort_unstable();
        Self {
            order: keyed.into_iter().map(|(_, root)| root).collect(),
            cursor: 0,
            step: Step::Idle,
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn event(&mut self) -> Option<Key> {
        if self.step != Step::Idle || self.order.is_empty() {
            return None;
        }
        let root = *self.order.get(self.cursor % self.order.len())?;
        self.cursor = (self.cursor + 1) % self.order.len();
        self.step = Step::Dial { root };
        Some(root)
    }

    #[must_use]
    pub const fn stepped(&self) -> Option<Key> {
        match self.step {
            Step::Idle => None,
            Step::Dial { root } => Some(root),
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn ended(&mut self, root: &Key) {
        if self.step == (Step::Dial { root: *root }) {
            self.step = Step::Idle;
        }
    }
}
