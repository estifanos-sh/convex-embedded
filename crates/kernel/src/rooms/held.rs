//! docs/spec/sync/peers.yaml, Due

use super::{BTreeMap, BTreeSet, Room, Scope};
use crate::stamped::Stamps;

/// docs/spec/sync/peers.yaml, Due
#[derive(Default)]
pub(super) struct Held {
    rooms: BTreeMap<Scope, Room>,
    due: BTreeSet<Scope>,
    /// docs/spec/runtime/dispatch.yaml, Reported
    moved: Stamps<Scope>,
    /// docs/spec/sync/peers.yaml, Room
    names: BTreeMap<String, Scope>,
}

impl Held {
    pub(super) fn get(&self, scope: &Scope) -> Option<&Room> {
        self.rooms.get(scope)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn lend(&mut self, scope: &Scope) -> Option<&mut Room> {
        let room = self.rooms.get_mut(scope)?;
        self.due.insert(scope.clone());
        self.moved.touch(scope);
        Some(room)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn visit(&mut self, scope: &Scope) -> Option<&mut Room> {
        #[cfg(feature = "counters")]
        super::VISITED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.lend(scope)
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
    pub(super) fn lend_all(&mut self) -> impl Iterator<Item = (&Scope, &mut Room)> {
        self.due.extend(self.rooms.keys().cloned());
        for scope in self.rooms.keys() {
            self.moved.touch(scope);
        }
        self.rooms.iter_mut()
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

    pub(super) fn insert(&mut self, scope: Scope, room: Room) {
        self.due.insert(scope.clone());
        self.moved.touch(&scope);
        self.names
            .insert(room.stream.name().to_owned(), scope.clone());
        self.rooms.insert(scope, room);
    }

    pub(super) fn remove(&mut self, scope: &Scope) -> Option<Room> {
        self.due.remove(scope);
        self.moved.forget(scope);
        let room = self.rooms.remove(scope)?;
        self.names.remove(room.stream.name());
        Some(room)
    }

    pub(super) fn clear(&mut self) {
        while let Some(scope) = self.rooms.keys().next().cloned() {
            self.remove(&scope);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reported; docs/spec/principles.yaml, Cost
    pub(super) fn moved(&self, seen: u64) -> (u64, impl Iterator<Item = (&Scope, &Room)>) {
        let moved = self
            .moved
            .since(seen)
            .filter_map(|scope| self.rooms.get_key_value(scope));
        (self.moved.last(), moved)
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

    pub(super) fn is_empty(&self) -> bool {
        self.rooms.is_empty()
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &Scope> {
        self.rooms.keys()
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Room> {
        self.rooms.values()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&Scope, &Room)> {
        self.rooms.iter()
    }
}
