//! docs/spec/sync/peers.yaml, Room, Due

use std::collections::{BTreeMap, BTreeSet};

use binding::{PeersDevice, PeersPart};
use remote::link::room::{Author, Device, Member, Stream};
use value::{Digest, Hex};

use super::{Place, Scope, Seats};
use crate::sealer::Seated;
use crate::stamped::Stamps;

pub(super) struct Room {
    pub(super) root: Digest,
    pub(super) members: Vec<Member>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) users: BTreeMap<Digest, String>,
    pub(super) stream: Stream,
    pub(super) carriers: BTreeMap<u32, Carrier>,
    /// docs/spec/sync/peers.yaml, Homes
    pub(super) asked: Option<Vec<[u8; 32]>>,
    /// docs/spec/runtime/dispatch.yaml, Reported
    pub(super) reported: Option<PeersPart>,
    places: usize,
}

/// docs/spec/sync/peers.yaml, Room
pub(super) struct Carrier {
    pub(super) link: u32,
    pub(super) stream: u32,
}

impl Room {
    pub(super) const fn new(
        root: Digest,
        members: Vec<Member>,
        users: BTreeMap<Digest, String>,
        stream: Stream,
    ) -> Self {
        Self {
            root,
            members,
            users,
            stream,
            carriers: BTreeMap::new(),
            asked: None,
            reported: None,
            places: 0,
        }
    }

    pub(super) fn devices(&self) -> impl Iterator<Item = &Device> {
        self.members.iter().flat_map(|member| &member.devices)
    }

    /// docs/spec/sync/peers.yaml, Room; docs/spec/principles.yaml, Cost
    pub(super) fn shared(&self, me: &[u8; 32]) -> bool {
        self.devices().any(|device| device.key != *me)
    }

    pub(super) fn member(&self, author: Author) -> Option<(&Member, &Device)> {
        self.members.iter().find_map(|member| {
            let device = member
                .devices
                .iter()
                .find(|device| device.author == author)?;
            Some((member, device))
        })
    }

    pub(super) fn holder(&self, key: &[u8; 32]) -> Option<&Member> {
        self.members
            .iter()
            .find(|member| member.devices.iter().any(|device| device.key == *key))
    }

    /// docs/spec/sync/peers.yaml, Observed
    pub(super) fn named(&self, author: Author) -> Option<PeersDevice> {
        let (member, device) = self.member(author)?;
        Some(PeersDevice {
            user: self.users.get(&member.root)?.clone(),
            device: Hex::encode(&device.key),
        })
    }
}

#[derive(Default)]
pub(super) struct Held {
    rooms: BTreeMap<Scope, Room>,
    /// docs/spec/sync/peers.yaml, Due
    due: BTreeSet<Scope>,
    /// docs/spec/runtime/dispatch.yaml, Reported
    moved: Stamps<Scope>,
    /// docs/spec/sync/peers.yaml, Room
    names: BTreeMap<String, Scope>,
    /// docs/spec/sync/peers.yaml, Keyrings
    rings: BTreeMap<Digest, Scope>,
    places: BTreeMap<Place, Scope>,
    vacated: BTreeSet<Scope>,
}

impl Held {
    pub(super) fn get(&self, scope: &Scope) -> Option<&Room> {
        self.rooms.get(scope)
    }

    pub(super) fn quiet(&mut self, scope: &Scope) -> Option<&mut Room> {
        self.rooms.get_mut(scope)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn lend(&mut self, scope: &Scope) -> Option<&mut Room> {
        let room = self.rooms.get_mut(scope)?;
        self.due.insert(scope.clone());
        self.moved.touch(scope);
        Some(room)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn lend_all(&mut self) -> impl Iterator<Item = &mut Room> {
        self.due.extend(self.rooms.keys().cloned());
        for scope in self.rooms.keys() {
            self.moved.touch(scope);
        }
        self.rooms.values_mut()
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn publish(&mut self, scope: &Scope, landing: remote::link::room::Delta) {
        let Some(room) = self.rooms.get_mut(scope) else {
            return;
        };
        if landing.moves() {
            self.due.insert(scope.clone());
        }
        self.moved.touch(scope);
        room.stream.publish(landing);
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn due(&self) -> Vec<Scope> {
        self.due.iter().cloned().collect()
    }

    /// docs/spec/sync/peers.yaml, Due; docs/spec/storage/end.md, Failed
    pub(super) fn settle(&mut self, scope: &Scope) {
        if self.rooms.get(scope).is_none_or(|room| !room.stream.owes()) {
            self.due.remove(scope);
        }
    }

    pub(super) fn insert(&mut self, scope: Scope, mut room: Room) {
        if let Some(old) = self.rooms.remove(&scope) {
            self.unring(&scope, &old.root);
            room.carriers = old.carriers;
            room.places = old.places;
            room.reported = old.reported;
        }
        self.due.insert(scope.clone());
        self.moved.touch(&scope);
        self.names
            .insert(room.stream.name().to_owned(), scope.clone());
        self.rings.insert(room.root, scope.clone());
        self.rooms.insert(scope, room);
    }

    pub(super) fn remove(&mut self, scope: &Scope) -> Option<Room> {
        self.due.remove(scope);
        self.moved.forget(scope);
        self.vacated.remove(scope);
        let room = self.rooms.remove(scope)?;
        self.names.remove(room.stream.name());
        self.unring(scope, &room.root);
        Some(room)
    }

    fn unring(&mut self, scope: &Scope, root: &Digest) {
        if self.rings.get(root) == Some(scope) {
            self.rings.remove(root);
        }
    }

    pub(super) fn drain(&mut self) -> BTreeMap<Scope, Room> {
        for scope in self.rooms.keys() {
            self.moved.forget(scope);
        }
        self.due.clear();
        self.names.clear();
        self.rings.clear();
        self.places.clear();
        self.vacated.clear();
        std::mem::take(&mut self.rooms)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn moves(&self, seats: Seats) -> BTreeMap<Place, Option<Seated>> {
        match seats {
            Seats::Moved(moved) => moved,
            Seats::Whole(whole) => {
                let mut moved: BTreeMap<_, _> = self
                    .places
                    .keys()
                    .map(|place| (place.clone(), None))
                    .collect();
                moved.extend(whole.into_iter().map(|(place, seat)| (place, Some(seat))));
                moved
            }
        }
    }

    pub(super) fn place(&mut self, place: Place, scope: Option<&Scope>) {
        if self.places.get(&place) == scope {
            return;
        }
        if let Some(left) = self.places.remove(&place)
            && let Some(room) = self.rooms.get_mut(&left)
        {
            room.places = room.places.saturating_sub(1);
            if room.places == 0 {
                self.vacated.insert(left);
            }
        }
        if let Some(scope) = scope
            && let Some(room) = self.rooms.get_mut(scope)
        {
            room.places = room.places.saturating_add(1);
            self.vacated.remove(scope);
            self.places.insert(place, scope.clone());
        }
    }

    pub(super) fn vacated(&self) -> Option<Scope> {
        self.vacated.first().cloned()
    }

    /// docs/spec/runtime/dispatch.yaml, Reported; docs/spec/principles.yaml, Cost
    pub(super) fn moved(&self, seen: u64) -> (u64, impl Iterator<Item = (&Scope, &Room)>) {
        let moved = self
            .moved
            .since(seen)
            .filter_map(|scope| self.rooms.get_key_value(scope));
        (self.moved.last(), moved)
    }

    /// docs/spec/runtime/kernel.yaml, Reported
    pub(super) fn unreport(&mut self) {
        for room in self.rooms.values_mut() {
            room.reported = None;
        }
    }

    /// docs/spec/sync/peers.yaml, Scope
    pub(super) fn accounts(&self) -> impl Iterator<Item = (&Scope, &Room)> {
        self.rooms
            .iter()
            .take_while(|(scope, _)| matches!(scope, Scope::Account { .. }))
    }

    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn named(&self, name: &str) -> Option<(&Scope, &Room)> {
        self.rooms.get_key_value(self.names.get(name)?)
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(super) fn ringed(&self, root: &Digest) -> Option<&Scope> {
        self.rings.get(root)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rooms.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&Scope, &Room)> {
        self.rooms.iter()
    }
}
