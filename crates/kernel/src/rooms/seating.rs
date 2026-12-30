//! docs/spec/sync/peers.yaml, Room, Scope

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use remote::link::room::{Author, Era, Members, Moved, Room as Order, Stream};
use storage::{EmbeddedStore, StorageError};
use value::Digest;

use super::held::Room;
use super::{Audience, Rooms, Scope};
use crate::sealer::Seated;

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

pub(super) struct Signer {
    me: [u8; 32],
    seed: seal::Seed,
}

impl Signer {
    fn decode((key, secret): (&[u8; 32], &[u8; 32])) -> Option<Self> {
        seal::Seed::take(secret.to_vec())
            .filter(|seed| seed.key() == *key)
            .map(|seed| Self { me: *key, seed })
    }

    pub(super) const fn me(&self) -> &[u8; 32] {
        &self.me
    }

    pub(super) const fn seed(&self) -> &seal::Seed {
        &self.seed
    }
}

impl Rooms {
    /// docs/spec/sync/peers.yaml, Room
    pub(crate) fn stand(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seats: Seats,
        stood: Option<(&[u8; 32], &[u8; 32])>,
        (principal, covers): (Option<&str>, Option<&dyn storage::room::Covers>),
    ) -> Result<Moved, StorageError> {
        self.signer = stood.and_then(Signer::decode);
        self.redial |= self.devices.restand();
        let mut asked = BTreeSet::new();
        let mut opened = false;
        for (place, seat) in self.held.moves(seats) {
            let (Some(mut seat), Some(stood)) = (seat, stood) else {
                self.held.place(place, None);
                continue;
            };
            if self
                .held
                .get(&seat.scope)
                .is_none_or(|room| room.root != seat.root)
            {
                self.enter((store, step), &mut seat, stood, covers)?;
                opened = true;
            }
            let Some(room) = self.held.lend(&seat.scope) else {
                continue;
            };
            let deleted = seat.deleted.iter();
            room.withheld = seat
                .withheld
                .iter()
                .copied()
                .chain(deleted.filter_map(|(root, _)| seat.members.place(root)))
                .collect();
            room.users = std::mem::take(&mut seat.users);
            // docs/spec/sync/peers.yaml, Room
            self.seated(&seat.scope);
            let Some(room) = self.held.lend(&seat.scope) else {
                continue;
            };
            if room.members != seat.members || room.stream.me() != Some(seat.me) {
                // docs/spec/sync/peers.yaml, Dialed
                let keyed = seat
                    .members
                    .keys()
                    .any(|(key, author)| room.members.key(author) != Some(key));
                self.unshown
                    .join(room.stream.seat(seat.me, &seat.members, covers)?);
                room.release(&seat.scope, step, &mut self.outbound)?;
                self.moved |= self.devices.seat(&seat.scope, &room.members, &seat.members);
                room.members = std::mem::take(&mut seat.members);
                if keyed {
                    self.redial = true;
                    self.part(&seat.scope);
                }
            }
            self.seated(&seat.scope);
            let Some(room) = self.held.lend(&seat.scope) else {
                continue;
            };
            self.unshown.join(follow(room, &seat, covers)?);
            self.held.place(place, Some(&seat.scope));
            asked.insert(seat.scope);
        }
        while let Some(scope) = self.held.vacated() {
            asked.remove(&scope);
            self.leave(step, &scope)?;
        }
        self.unlink_unseated();
        self.ask(&asked);
        self.house(step, &asked, principal)?;
        if opened && covers.is_none() {
            let moved = self.down(step)?;
            self.unshown.join(moved);
        }
        Ok(std::mem::take(&mut self.unshown))
    }

    fn enter(
        &mut self,
        (store, step): (&Arc<EmbeddedStore>, &storage::Step<'_>),
        seat: &mut Seated,
        stood: (&[u8; 32], &[u8; 32]),
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(), StorageError> {
        let (stream, shown) = Self::opened(store, seat, stood, covers)?;
        self.unshown.join(shown);
        if let Some(old) = self.held.lend(&seat.scope) {
            old.release(&seat.scope, step, &mut self.outbound)?;
        }
        self.part(&seat.scope);
        self.untold.insert(seat.root);
        let old = self.held.get(&seat.scope);
        if let Some(old) = old
            && old.asked.is_some()
        {
            self.unhanded.insert(old.root);
        }
        let none = Members::default();
        self.moved |= self.devices.seat(
            &seat.scope,
            old.map_or(&none, |room| &room.members),
            &seat.members,
        );
        self.held.insert(
            seat.scope.clone(),
            Room::new(
                seat.root,
                seat.table.clone(),
                seat.members.clone(),
                seat.users.clone(),
                stream,
            ),
        );
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room
    fn opened(
        store: &Arc<EmbeddedStore>,
        seat: &mut Seated,
        (key, secret): (&[u8; 32], &[u8; 32]),
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(Stream, Moved), StorageError> {
        let mut stream = Stream::new(
            (Arc::clone(store), seat.scope.clone()),
            seat.root,
            *key,
            seat.me,
            secret,
            &seat.members,
            (
                std::mem::take(&mut seat.tables),
                std::rc::Rc::clone(&seat.rule),
            ),
        );
        let mut moved = logged(&mut stream, &seat.before, &seat.log, covers)?;
        moved.join(stream.restore(covers)?.1);
        stream.dial();
        Ok((stream, moved))
    }

    /// docs/spec/sync/peers.yaml, Room, Overlaid
    fn leave(&mut self, step: &storage::Step<'_>, scope: &Scope) -> Result<(), StorageError> {
        let moved = self.unseat(step, scope)?;
        self.unshown.join(moved);
        self.convicts.forget(scope);
        let Some(room) = self.held.remove(scope) else {
            return Ok(());
        };
        if let Some(part) = room.reported {
            self.observation.leave(scope.clone(), part.scope);
        }
        if room.asked.is_some() {
            self.unhanded.insert(room.root);
        }
        self.moved |= self.devices.seat(scope, &room.members, &Members::default());
        self.part(scope);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Overlaid
    fn unseat(&mut self, store: &storage::Step<'_>, scope: &Scope) -> Result<Moved, StorageError> {
        let Some(room) = self.held.lend(scope) else {
            return Ok(Moved::default());
        };
        room.release(scope, store, &mut self.outbound)?;
        if self.signer.is_none() {
            return Ok(Moved::default());
        }
        let only = BTreeSet::from([scope.clone()]);
        self.event(store, Some(&only), |event, streams, _| {
            let Some((_, reading)) = streams.iter_mut().find(|(at, _)| at == scope) else {
                return Ok(Moved::default());
            };
            let name = reading.name().to_owned();
            let ((again, me), mut moved) =
                reading.lend_in(event, |_, order| (order.met(), order.room.me()))?;
            moved.join(reading.unseat_in(event)?);
            let again: Vec<(String, String)> = again.into_iter().collect();
            event.clear(&name, me, &again)?;
            Ok(moved)
        })
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear; docs/spec/sync/peers.yaml, Forked
    pub(crate) fn clear(&mut self) -> Vec<(String, Author)> {
        let anchors = self
            .held
            .iter()
            .filter_map(|(_, room)| Some((room.stream.name().to_owned(), room.stream.me()?)))
            .collect();
        self.cut();
        for (scope, room) in self.held.drain() {
            self.convicts.forget(&scope);
            if let Some(part) = room.reported {
                self.observation.leave(scope, part.scope);
            }
            if room.asked.is_some() {
                self.unhanded.insert(room.root);
            }
        }
        self.devices.unseat_all();
        self.dials_owed = false;
        self.unshown = Moved::default();
        self.told = None;
        self.untold.clear();
        anchors
    }
}

/// docs/spec/sync/keys.yaml, Succeeded
fn logged(
    stream: &mut Stream,
    before: &[Vec<(Digest, Era)>],
    log: &[(Digest, Era)],
    covers: Option<&dyn storage::room::Covers>,
) -> Result<Moved, StorageError> {
    let mut moved = Moved::default();
    for (at, held) in before.iter().map(Vec::as_slice).chain([log]).enumerate() {
        if at == 0 {
            let successions = held.first().map_or_default(|(_, era)| era.successions);
            moved.join(stream.order(covers, |room, _| room.root(successions))?.1);
        } else {
            let first = held.first().map_or([0; 32], |(digest, _)| *digest);
            moved.join(
                stream
                    .order(covers, |room, landings| room.succeed(first, landings))?
                    .1,
            );
        }
        moved.join(grow(stream, held, covers)?);
    }
    Ok(moved)
}

/// docs/spec/sync/peers.yaml, Room
fn grow(
    stream: &mut Stream,
    log: &[(Digest, Era)],
    covers: Option<&dyn storage::room::Covers>,
) -> Result<Moved, StorageError> {
    let past =
        |length: u32| usize::try_from(length).map_or(log.len(), |held| held.saturating_add(1));
    let grown = stream
        .room(Order::length)
        .is_none_or(|length| past(length) < log.len());
    if !grown {
        return Ok(Moved::default());
    }
    Ok(stream
        .order(covers, |room, landings| {
            for (digest, era) in log.iter().skip(past(room.length())) {
                room.extend(*era, *digest, landings);
            }
        })?
        .1)
}

/// docs/spec/sync/peers.yaml, Room
fn follow(
    room: &mut Room,
    seat: &Seated,
    covers: Option<&dyn storage::room::Covers>,
) -> Result<Moved, StorageError> {
    let mut moved = grow(&mut room.stream, &seat.log, covers)?;
    for root in &seat.removed {
        if let Some(removed) = room.stream.removed_root(root)? {
            moved.join(removed);
        }
    }
    moved.join(
        room.stream
            .order(covers, |order, _| order.answer(seat.read))?
            .1,
    );
    Ok(moved)
}
