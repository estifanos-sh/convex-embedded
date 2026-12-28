//! docs/spec/sync/peers.yaml, Keyrings; docs/spec/storage/durability.md, Marker

use std::collections::VecDeque;

use binding::CoreEffect;
use remote::link::room::{Moved, Out};
use storage::StorageError;

use super::devices::Refusal;
use super::held::Room;
use super::links::Record;
use super::{Reach, Rooms, Scope};
use crate::outbox::Outbox;
use crate::sealer::Sealer;

#[derive(Default)]
pub(super) struct Outbound {
    /// docs/spec/storage/durability.md, Marker
    fence: Option<(u32, u64)>,
    effects: Vec<CoreEffect>,
}

impl Outbound {
    pub(super) fn push(&mut self, effect: CoreEffect) {
        self.effects.push(effect);
    }
}

/// docs/spec/storage/end.md, Failed
#[derive(Default)]
pub(super) struct Unanswered {
    tips: VecDeque<(Scope, u32, Vec<remote::link::wire::Tip>, bool)>,
    ranges: VecDeque<(Scope, u32, [u8; 32], Vec<remote::link::senders::Range>)>,
}

impl Room {
    pub(super) fn release(
        &mut self,
        scope: &Scope,
        store: &storage::Step<'_>,
        outbound: &mut Outbound,
    ) -> Result<Vec<[u8; 32]>, StorageError> {
        let mut dials = Vec::new();
        if self.stream.fencing() {
            let fence = store.lifecycle().fence_after()?;
            outbound.fence = Some((store.identity().sends()?, fence));
        }
        let outs: Vec<Out> = self.stream.effects().collect();
        for out in outs {
            let refusal = out.refusal().map(str::to_owned);
            match out {
                Out::Fence => {}
                Out::Send { link, message } => {
                    if let Some(&at) = self.carriers.get(&link) {
                        let said = self.stream.encode(&message);
                        let head = Record::Said {
                            scope: scope.clone(),
                            length: said.len(),
                        };
                        outbound.push(head.transmit(at, &said));
                    }
                }
                Out::Refuse { link } | Out::Fault { link } | Out::Undecoded { link } => {
                    if let Some(&at) = self.carriers.get(&link) {
                        outbound.push(CoreEffect::Unlink { link: at, refusal });
                    }
                }
                Out::Dial { key } => dials.push(key),
            }
        }
        Ok(dials)
    }
}

impl Rooms {
    /// docs/spec/sync/peers.yaml, Committed; docs/spec/storage/durability.md, Marker
    pub(crate) fn drain(
        &mut self,
        store: &storage::Step<'_>,
        endpoint: Reach<'_>,
        outbox: &mut Outbox,
        sealer: &mut Sealer,
    ) -> Result<Moved, StorageError> {
        self.tell(store, sealer)?;
        if matches!(endpoint, Reach::Open(_)) && std::mem::take(&mut self.redial) {
            for room in self.held.lend_all() {
                room.stream.dial();
            }
        }
        for scope in self.held.due() {
            let Some(room) = self.held.lend(&scope) else {
                continue;
            };
            let dials = room.release(&scope, store, &mut self.outbound)?;
            self.dials_owed |= !dials.is_empty();
            for key in dials {
                self.devices.want(key);
            }
            self.held.settle(&scope);
        }
        if let Some((sends, fence)) = self.outbound.fence.take() {
            outbox.mark(sends, fence);
        }
        for effect in self.outbound.effects.drain(..) {
            if let CoreEffect::Unlink {
                refusal: Some(refusal),
                ..
            } = &effect
            {
                self.refusal = Some(Refusal::reported(refusal));
            }
            outbox.effect(&effect);
        }
        if self.dials_owed
            && let Reach::Open(relay) = endpoint
        {
            self.dial(store, relay, outbox)?;
        }
        self.dials_owed = false;
        Ok(std::mem::take(&mut self.unshown))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    fn tell(&mut self, store: &storage::Step<'_>, sealer: &mut Sealer) -> Result<(), StorageError> {
        let seen = sealer.seen();
        let since = self
            .told
            .as_ref()
            .filter(|told| seen.is_some_and(|seen| seen.load == told.load));
        match (&since, &seen) {
            (Some(told), Some(seen)) if told.keeps != seen.keeps => {
                self.untold.extend(sealer.kept(since));
            }
            (None, seen) if seen.is_some() || self.told.is_some() => {
                self.untold
                    .extend(self.held.iter().map(|(_, room)| room.root));
            }
            (Some(_) | None, _) => {}
        }
        self.told = seen;
        while let Some(root) = self.untold.first().copied() {
            if let Some(scope) = self.held.ringed(&root).cloned()
                && let Some(room) = self.held.lend(&scope)
            {
                let tip = sealer.tip(store, &root)?;
                self.unshown.join(room.stream.keyrings(tip.as_slice())?);
            }
            self.untold.remove(&root);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn keyrings(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut seal::Entropy,
        sealer: &mut Sealer,
    ) -> Result<(bool, Moved), StorageError> {
        let mut brought = Vec::new();
        for scope in self.held.due() {
            let Some(room) = self.held.lend(&scope) else {
                continue;
            };
            let (tips, records) = room.stream.asked();
            self.unanswered.tips.extend(
                tips.into_iter()
                    .map(|(link, tips, reply)| (scope.clone(), link, tips, reply)),
            );
            for (link, mut records) in records {
                let ranges = std::mem::take(&mut records.ranges);
                if !ranges.is_empty() {
                    self.unanswered
                        .ranges
                        .push_back((scope.clone(), link, records.root, ranges));
                }
                brought.push(records);
            }
        }
        let keyed = sealer.linked(store, entropy, brought)?;
        self.tell(store, sealer)?;
        while let Some((scope, link, tips, reply)) = self.unanswered.tips.front() {
            let (records, more) = sealer.lacks(store, tips)?;
            if let Some(room) = self.held.lend(scope) {
                room.stream.keys(*link, records)?;
                if more && !*reply {
                    self.unshown.join(room.stream.tell(*link, true)?);
                }
            }
            self.unanswered.tips.pop_front();
        }
        while let Some((scope, link, root, ranges)) = self.unanswered.ranges.front() {
            let records = sealer.ranged(store, root, ranges)?;
            if let (Some(records), Some(room)) = (records, self.held.lend(scope)) {
                room.stream.keys(*link, vec![records])?;
            }
            self.unanswered.ranges.pop_front();
        }
        Ok((keyed, std::mem::take(&mut self.unshown)))
    }
}
