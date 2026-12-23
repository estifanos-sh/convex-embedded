//! docs/spec/sync/peers.yaml, Due

use super::{BTreeMap, BTreeSet, Room, Scope};

/// docs/spec/sync/peers.yaml, Due
#[derive(Default)]
pub(super) struct Held {
    rooms: BTreeMap<Scope, Room>,
    due: BTreeSet<Scope>,
}

impl Held {
    pub(super) fn get(&self, scope: &Scope) -> Option<&Room> {
        self.rooms.get(scope)
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn lend(&mut self, scope: &Scope) -> Option<&mut Room> {
        let room = self.rooms.get_mut(scope)?;
        self.due.insert(scope.clone());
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
        room.stream.publish(landing);
    }

    /// docs/spec/sync/peers.yaml, Due
    pub(super) fn lend_all(&mut self) -> impl Iterator<Item = (&Scope, &mut Room)> {
        self.due.extend(self.rooms.keys().cloned());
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
        self.rooms.insert(scope, room);
    }

    pub(super) fn remove(&mut self, scope: &Scope) -> Option<Room> {
        self.due.remove(scope);
        self.rooms.remove(scope)
    }

    pub(super) fn clear(&mut self) {
        self.due.clear();
        self.rooms.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.rooms.is_empty()
    }

    pub(super) fn contains_key(&self, scope: &Scope) -> bool {
        self.rooms.contains_key(scope)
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
