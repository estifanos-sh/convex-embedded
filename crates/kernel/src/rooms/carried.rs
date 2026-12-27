//! docs/spec/sync/peers.yaml, Released, Unsigned, Unproved, Carried

use std::collections::BTreeMap;

use remote::link::room::{Moved, Principal};
use storage::StorageError;

use super::{Rooms, Scope};

impl Rooms {
    /// docs/spec/sync/peers.yaml, Released, Unsigned
    pub(crate) fn settled(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
        (mutation_id, rejected): (&str, bool),
        framed: Option<&[(String, Vec<u32>)]>,
    ) -> Result<Moved, StorageError> {
        self.decided(store, principal, Some((mutation_id, rejected)), framed)
    }

    /// docs/spec/sync/peers.yaml, Unproved, Carried
    pub(crate) fn refused(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
    ) -> Result<Moved, StorageError> {
        self.decided(store, principal, None, None)
    }

    fn decided(
        &mut self,
        store: &storage::Step<'_>,
        principal: Principal,
        settlement: Option<(&str, bool)>,
        framed: Option<&[(String, Vec<u32>)]>,
    ) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let framed: Option<BTreeMap<Scope, &[u32]>> = framed.map(|rooms| {
            rooms
                .iter()
                .filter_map(|(room, units)| {
                    Some((self.held.named(room)?.0.clone(), units.as_slice()))
                })
                .collect()
        });
        let only = framed.as_ref().map(|rooms| rooms.keys().cloned().collect());
        self.event(store, only.as_ref(), |event, streams, seed| {
            let mut moved = Moved::default();
            for (scope, stream) in streams {
                let units = framed.as_ref().and_then(|rooms| rooms.get(scope).copied());
                let units = units.unwrap_or_default();
                moved.join(
                    stream
                        .lend_in(event, |stream, order| {
                            if let Some((mutation, rejected)) = settlement {
                                order.room.claims_mut().settle(mutation, rejected);
                                if units.is_empty() {
                                    order.room.answered(&principal.writer, principal.counter);
                                    return;
                                }
                            }
                            let Some(seed) = seed else {
                                return;
                            };
                            let sign = &mut |said: &[u8]| seed.said(said);
                            if settlement.is_some() {
                                stream.settled(order, principal, units, sign);
                            } else {
                                stream.refused(order, principal, sign);
                            }
                        })?
                        .1,
                );
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(crate) fn custody(
        &mut self,
        store: &storage::Step<'_>,
        up: bool,
        deferred: Option<i64>,
    ) -> Result<Vec<remote::Carry>, StorageError> {
        let Some(scope) = self.held.accounts().next().map(|(scope, _)| scope.clone()) else {
            self.custodied = None;
            return Ok(Vec::new());
        };
        let Some(room) = self.held.lend(&scope) else {
            return Ok(Vec::new());
        };
        room.stream.lane(up);
        if room.stream.returned() || up {
            self.custodied = None;
        }
        if !up {
            let (current, origin) = (store.identity().own()?, store.identity().root()?);
            // docs/spec/sync/reclaim.yaml, Fresh, Owners
            let retired = store.identity().retired()?;
            let outbound = store.writes();
            let barrier = outbound.barrier()?.into_iter().chain(deferred).min();
            while let Some((seq, queued)) =
                outbound.after(self.custodied.map(i64::cast_unsigned))?
            {
                let push = queued.push;
                // docs/spec/runtime/kernel.yaml, Barred
                if barrier.is_some_and(|barrier| seq.cast_signed() > barrier) {
                    break;
                }
                let writer = retired
                    .iter()
                    .find(|(_, through)| seq.cast_signed() <= *through)
                    .map_or(current, |(replica, _)| *replica);
                let replica = remote::link::wire::Replica {
                    id: writer.id,
                    root: origin,
                    key: writer.key,
                };
                // docs/spec/files/upload.yaml, Order
                // docs/spec/fields/base.yaml, Restart
                if queued.replayed.is_some()
                    || !push.held.is_empty()
                    || !queued.sealed.is_empty()
                    || !push.files.is_empty()
                    || push.uploads > 0
                    || store.files().waits(
                        &push.args,
                        &push.files,
                        &mut push
                            .revision_checkpoints
                            .iter()
                            .filter_map(|checkpoint| checkpoint.revision.as_ref()),
                    )?
                    // docs/spec/sync/keys.yaml, Withheld
                    || !remote::unfiled(store, &storage::handles(&push.args, &[], &[]))?.is_empty()
                    || !room.stream.hand(replica, &push)
                {
                    break;
                }
                self.custodied = Some(seq.cast_signed());
            }
        }
        if room.stream.carries().is_empty() {
            return Ok(Vec::new());
        }
        let after = store
            .writes()
            .last()?
            .map_or_default(storage::CommitSeq::cast_signed);
        let Some(room) = self.held.get(&scope) else {
            return Ok(Vec::new());
        };
        let frames = room
            .stream
            .carries()
            .iter()
            .map(|(replica, push)| self.signed(&replica.writer(), push.counter))
            .collect::<Result<Vec<_>, _>>()?;
        let Some(room) = self.held.lend(&scope) else {
            return Ok(Vec::new());
        };
        Ok(room
            .stream
            .carrying()
            .into_iter()
            .zip(frames)
            .map(|((replica, push), frames)| remote::Carry {
                replica,
                push,
                frames,
                after,
            })
            .collect())
    }

    fn signed(
        &self,
        replica: &storage::Replica,
        counter: u64,
    ) -> Result<Vec<storage::room::Pushed>, StorageError> {
        let principal = Principal::replica(replica, counter);
        self.held
            .iter()
            .filter_map(|(_, held)| {
                let carried = held.stream.carried(principal).transpose()?;
                Some(carried.map(|(header, signature)| storage::room::Pushed {
                    room: held.stream.name().to_owned(),
                    header,
                    signature,
                    claims: Vec::new(),
                }))
            })
            .collect()
    }
}
