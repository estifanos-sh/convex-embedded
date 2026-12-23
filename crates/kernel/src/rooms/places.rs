//! docs/spec/sync/peers.yaml, Room

use super::{Audience, BTreeMap, BTreeSet, Digest, Member, Scope, Seated};

/// docs/spec/sync/peers.yaml, Room, Scope
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    Account,
    Audience(Audience),
}

/// docs/spec/sync/peers.yaml, Room
pub(crate) enum Seats {
    Whole(BTreeMap<Place, Seated>),
    Moved(BTreeMap<Place, Option<Seated>>),
}

/// docs/spec/sync/peers.yaml, Room; docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Places {
    of: BTreeMap<Place, Scope>,
    scopes: BTreeMap<Scope, BTreeSet<Place>>,
    vacated: BTreeSet<Scope>,
    rings: BTreeMap<Digest, Scope>,
    devices: BTreeMap<[u8; 32], BTreeSet<Scope>>,
}

impl Places {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn moved(&self, seats: Seats) -> BTreeMap<Place, Option<Seated>> {
        match seats {
            Seats::Moved(moved) => moved,
            Seats::Whole(whole) => {
                let mut moved: BTreeMap<_, _> =
                    self.of.keys().map(|place| (place.clone(), None)).collect();
                moved.extend(whole.into_iter().map(|(place, seat)| (place, Some(seat))));
                moved
            }
        }
    }

    pub(super) fn place(&mut self, place: Place, scope: Option<&Scope>) {
        if self.of.get(&place) == scope {
            return;
        }
        if let Some(left) = self.of.remove(&place)
            && let Some(places) = self.scopes.get_mut(&left)
        {
            places.remove(&place);
            if places.is_empty() {
                self.scopes.remove(&left);
                self.vacated.insert(left);
            }
        }
        if let Some(scope) = scope {
            self.vacated.remove(scope);
            self.scopes
                .entry(scope.clone())
                .or_default()
                .insert(place.clone());
            self.of.insert(place, scope.clone());
        }
    }

    pub(super) fn vacated(&self) -> Option<Scope> {
        self.vacated.first().cloned()
    }

    pub(super) fn left(&mut self, scope: &Scope) {
        self.vacated.remove(scope);
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(super) fn ring(&self, root: &Digest) -> Option<&Scope> {
        self.rings.get(root)
    }

    pub(super) fn rooted(&mut self, scope: &Scope, before: Option<Digest>, after: Option<Digest>) {
        if let Some(before) = before
            && self.rings.get(&before) == Some(scope)
        {
            self.rings.remove(&before);
        }
        if let Some(after) = after {
            self.rings.insert(after, scope.clone());
        }
    }

    /// docs/spec/sync/peers.yaml, Room, Homes
    pub(super) fn devices(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.devices.keys()
    }

    pub(super) fn holding(&self, key: &[u8; 32]) -> Option<&BTreeSet<Scope>> {
        self.devices.get(key)
    }

    /// docs/spec/sync/peers.yaml, Homes
    pub(super) fn seat(
        &mut self,
        scope: &Scope,
        before: &[Member],
        after: &[Member],
    ) -> Option<BTreeSet<[u8; 32]>> {
        let keys = |members: &[Member]| -> BTreeSet<[u8; 32]> {
            members
                .iter()
                .flat_map(|member| member.devices.iter().map(|device| device.key))
                .collect()
        };
        let (before, after) = (keys(before), keys(after));
        let mut moved = false;
        for key in after.difference(&before) {
            let scopes = self.devices.entry(*key).or_default();
            moved |= scopes.is_empty();
            scopes.insert(scope.clone());
        }
        let mut gone = BTreeSet::new();
        for key in before.difference(&after) {
            if let Some(scopes) = self.devices.get_mut(key) {
                scopes.remove(scope);
                if scopes.is_empty() {
                    self.devices.remove(key);
                    gone.insert(*key);
                }
            }
        }
        (moved || !gone.is_empty()).then_some(gone)
    }
}
