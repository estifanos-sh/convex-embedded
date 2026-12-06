//! docs/spec/sync/peers.yaml, Fingers: a room's overlay. Each account sits on the room's ring at
//! `digest(room, root, admitting entry)` under `sync/room-ring`, its devices adjacent, and each end
//! links to the members at offsets ±2^i for every i with 2^i below the room's accounts, so a
//! coalition smaller than the circulant graph's connectivity leaves every two honest ends joined
//! (`lean/Embedded/Room.lean`, `fingers_live`). Tree runs over these links; a link that is not the
//! far end's upstream for an author carries the author's head, and a head past what the upstream
//! delivered moves the upstream to the link that sent it, so a withholder is routed around on
//! evidence, never on a clock. The witness steps through the room's accounts on the end's own
//! session events, so any coalition is passed within as many events as the room has accounts.

use std::collections::{BTreeMap, BTreeSet};

use value::{Domain, Hasher};

use super::tree::{Forest, Key};

/// A head as a link carries it: the room author (account place, device place) and turn, 12 bytes.
pub const HEAD: usize = 12;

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
    /// Each account's devices, by root.
    seats: BTreeMap<Key, Vec<Key>>,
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
            accounts.insert(seat.root, seat.devices.clone());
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
        self.seats.insert(seat.root, seat.devices.clone());
    }

    /// The account `root` left the room: its devices leave the ring, and are answered.
    pub fn remove(&mut self, root: &Key) -> Vec<Key> {
        let devices = self.seats.remove(root).unwrap_or_default();
        for device in &devices {
            if let Some(place) = self.of.remove(device) {
                let at = self.index(&place, device);
                self.devices.remove(at);
                self.places.remove(at);
            }
        }
        devices
    }

    /// The members `end` links to: one at each offset ±2^i around the ring, 2^i below the
    /// room's accounts; none for a key the ring does not hold.
    #[must_use]
    pub fn fingers(&self, end: &Key) -> BTreeSet<Key> {
        let mut fingers = BTreeSet::new();
        let Some(place) = self.of.get(end) else {
            return fingers;
        };
        let at = self.index(place, end);
        let length = self.devices.len();
        let mut step = 1_usize;
        while step < self.seats.len() {
            let ahead = step % length;
            for offset in [ahead, length - ahead] {
                if let Some(far) = self.devices.get((at + offset) % length)
                    && far != end
                {
                    fingers.insert(*far);
                }
            }
            step <<= 1;
        }
        fingers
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
}

impl Overlay {
    #[must_use]
    pub fn new(room: Key, seats: &[Seat]) -> Self {
        let ring = Ring::new(&room, seats);
        let mut forest = Forest::room(room);
        for end in ring.devices() {
            for far in ring.fingers(end) {
                forest.insert(end, &far);
            }
        }
        Self { ring, forest }
    }

    #[must_use]
    pub const fn ring(&self) -> &Ring {
        &self.ring
    }

    /// The account `seat` joined the room: its devices take their places, and each finger link
    /// the ring moved joins or leaves Tree's forest, the rest kept.
    pub fn admitted(&mut self, seat: &Seat) {
        self.ring.insert(seat);
        self.relink();
    }

    /// The account `root` left the room: its devices' links leave Tree's forest, and each finger
    /// link the ring moved joins or leaves it.
    pub fn removed(&mut self, root: &Key) {
        for device in self.ring.remove(root) {
            for far in self.forest.near(&device) {
                self.forest.remove(&device, &far);
            }
        }
        self.relink();
    }

    /// Moves the forest's links to the ring's fingers: the new links join before the old leave, so
    /// a leaving tree link's replacement is already in the set.
    fn relink(&mut self) {
        let mut joining = Vec::new();
        let mut leaving = Vec::new();
        for end in self.ring.devices() {
            let fingers = self.ring.fingers(end);
            let held: BTreeSet<Key> = self.forest.near(end).into_iter().collect();
            joining.extend(
                fingers
                    .difference(&held)
                    .filter(|far| end < *far)
                    .map(|far| (*end, *far)),
            );
            leaving.extend(
                held.difference(&fingers)
                    .filter(|far| end < *far)
                    .map(|far| (*end, *far)),
            );
        }
        for (a, b) in &joining {
            self.forest.insert(a, b);
        }
        for (a, b) in &leaving {
            self.forest.remove(a, b);
        }
    }

    /// The links `end` holds: its own fingers and those that finger it, which ±2^i makes the same.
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
/// turn this end holds, the greatest a head or `hello` named, and the link it takes the author
/// from.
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

/// A move of `author`'s upstream to `link`, which the end takes from past `from`, its own vector,
/// at once: frames still in flight from the old upstream are skipped as held.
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
        route.held = route.held.max(turn);
        route.heard = route.heard.max(turn);
    }

    /// A head from `link`: a turn past what this end holds moves the author's upstream there.
    pub fn heard(&mut self, link: u32, head: Head) -> Option<Move> {
        if self.ignored.contains(&link) {
            return None;
        }
        let route = self.authors.entry(head.author).or_default();
        route.heard = route.heard.max(head.turn);
        if head.turn <= route.held || route.via == Some(link) {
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
    stepping: bool,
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
            stepping: false,
        }
    }

    /// One of the end's own session events: the account the next step witnesses, none while a
    /// step is in flight. A linked account's step ends at once ([`Self::ended`]).
    pub fn event(&mut self) -> Option<Key> {
        if self.stepping || self.order.is_empty() {
            return None;
        }
        let account = *self.order.get(self.cursor % self.order.len())?;
        self.cursor = (self.cursor + 1) % self.order.len();
        self.stepping = true;
        Some(account)
    }

    /// The step ended: its `hello` drained whole, or its link closed.
    pub const fn ended(&mut self) {
        self.stepping = false;
    }
}
