//! docs/spec/runtime/kernel.yaml, Sessioned, Mapped, Barred

use std::collections::BTreeSet;

use binding::{CoreAnswer, Failure, Stand};
use remote::RemoteError;
use storage::StorageError;

use super::{
    Anchored, Args, Asked, Deployed, Hosted, Maker, Mapped, Parked, Plain, ended, map, unanswered,
    undeployed, unmapped, unreachable,
};
use crate::calls::{CallId, Origin};
use crate::client::{ClientState, Looked};
use crate::open::Open;
use crate::turn::Turn;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Sessioned
    #[inline(never)]
    pub(crate) fn send_hosted(&mut self, turn: &mut Turn<'_>) {
        // docs/spec/runtime/kernel.yaml, Sessioned
        if self.reconciling(turn.life)
            || self.copying(turn.life)
            || !turn.life.is_open() && turn.life.carrying()
        {
            return;
        }
        if self.hosted.unplaced()
            && turn.life.is_open()
            && self.handlers.is_none()
            && !self.routing()
        {
            self.unplaced(turn);
            return;
        }
        let stirred = std::mem::take(&mut self.hosted.stirred);
        let moved = std::mem::replace(&mut self.hosted.judged, self.calls.changes())
            != self.calls.changes();
        if !stirred && !moved {
            return;
        }
        let open = turn.life.is_open();
        let deployed = self.deployed();
        if stirred {
            let speaks = self.speaks();
            let speaks = speaks.as_ref();
            self.fence_left(turn, speaks);
            self.send_lookups();
            self.send_actions(turn, open, deployed, speaks);
            self.send_deferred(turn, open, deployed);
            self.send_mutations(turn, open, deployed, speaks);
        }
        self.send_queries(turn, open, deployed);
    }

    /// docs/spec/patterns.yaml, Subject
    fn speaks(&self) -> Option<Maker> {
        match &self.client {
            ClientState::Active(client) => client.speaks(),
            ClientState::Idle(_) => None,
        }
    }

    /// docs/spec/patterns.yaml, Subject
    pub(crate) fn maker(&mut self, stand: &Stand) -> Maker {
        let holder = match stand {
            Stand::Any => self.identity.holder(),
            Stand::Provider { .. } | Stand::Partition { .. } => None,
        };
        let Some(source) = holder else {
            return Maker::As(self.calls.standing().subject());
        };
        let mut maker = Maker::Under(source);
        maker.hand(&self.identity, None);
        maker
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn send_lookups(&mut self) {
        let speaks = self.speaks();
        if let ClientState::Active(client) = &mut self.client
            && speaks == Some(Maker::As(self.calls.standing().subject()))
        {
            for rows in self.calls.unasked() {
                client.lookup(rows);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn looked(&mut self, turn: &mut Turn<'_>, looked: Vec<Looked>) {
        for (rows, answer) in looked {
            let named = match answer {
                Ok(remote::Answered::Looked(named)) => named,
                Err(RemoteError::Closed | RemoteError::Exited(_)) => {
                    self.calls.unlooked(rows);
                    self.hosted.stir();
                    continue;
                }
                Err(error) if crate::handlers::crossed(&error) => {
                    self.calls.exceeded(rows);
                    self.hosted.keyed();
                    continue;
                }
                _ => vec![remote::Named::Unnamed; rows.len()],
            };
            let maps: Vec<storage::RemoteIdMap> = rows
                .iter()
                .zip(&named)
                .filter_map(|((table, row), named)| match named {
                    remote::Named::Lineage(lineage) => Some(storage::RemoteIdMap {
                        table: table.clone(),
                        server_document_id: row.clone(),
                        local_document_id: lineage.clone(),
                    }),
                    remote::Named::Unnamed | remote::Named::Refused(_) => None,
                })
                .collect();
            let filed = turn
                .stored(&mut |step| step.ids().name(&maps))
                .map(|mut pairs| {
                    let renamed: Vec<_> = pairs.moved().collect();
                    self.watches.placed(&renamed);
                });
            let mapped = rows
                .into_iter()
                .zip(&named)
                .map(|(row, named)| {
                    let lineage = matches!(named, remote::Named::Lineage(_));
                    (row, lineage && filed.is_ok())
                })
                .collect();
            if let Err(error) = filed {
                turn.out.effect(&binding::CoreEffect::Trace {
                    span: "store.looked".to_owned(),
                    failure: Failure::from(error),
                });
            }
            self.calls.looked(mapped);
            self.hosted.keyed();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken
    pub(crate) fn refuse_hosted(&mut self, turn: &mut Turn<'_>) {
        let placing = std::mem::take(&mut self.hosted.placing).into_iter();
        let unplaced = placing.filter_map(|(_, placing)| match placing {
            Anchored::Deferred(asked) => Some(*asked),
            Anchored::Sent { .. } => None,
        });
        self.hosted.mutations.extend(unplaced);
        self.send_actions(turn, false, Deployed::None, None);
        self.send_deferred(turn, false, Deployed::None);
        self.send_mutations(turn, false, Deployed::None, None);
    }

    /// docs/spec/sync/hosted.yaml, Ids
    fn send_actions(
        &mut self,
        turn: &mut Turn<'_>,
        open: bool,
        deployed: Deployed,
        speaks: Option<&Maker>,
    ) {
        if !open || matches!(deployed, Deployed::None | Deployed::Refused) {
            for parked in self.hosted.awaiting.drain() {
                match parked {
                    Parked::Action(asked) => {
                        self.hosted.waiting.insert(asked.call, asked);
                    }
                    Parked::Mutation(asked) => self.hosted.mutations.push(asked),
                    Parked::Watch(watch) => {
                        self.hosted.unsent.insert(watch);
                    }
                }
            }
            let sessions = std::mem::take(&mut self.hosted.sessions);
            self.hosted.waiting.extend(sessions);
        }
        let mut waiting = std::mem::take(&mut self.hosted.waiting);
        while let Some((call, asked)) = waiting.pop_first() {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if self.unsent(turn, open, deployed, &asked) {
                continue;
            }
            let held = (turn.store, &mut turn.budget.broken);
            let mapped = self
                .hosted
                .read(held, &mut turn.budget.slots.hosted, |step| {
                    #[cfg(feature = "counters")]
                    storage::owed("asked")?;
                    map(step, asked.args())
                });
            let Some(mapped) = mapped else {
                self.hosted.waiting.insert(call, asked);
                self.hosted.waiting.append(&mut waiting);
                return;
            };
            let Some(asked) = self.map_args(turn, asked, mapped, Parked::Action) else {
                continue;
            };
            match (&mut self.client, deployed) {
                (_, Deployed::None) => self.settle(turn, asked.call, undeployed()),
                (ClientState::Active(client), _) if asked.goes(speaks) => client.action(asked),
                (_, Deployed::Reachable) => {
                    self.hosted.sessions.insert(asked.call, asked);
                }
                (_, Deployed::Refused) => {
                    let refusal = self.refusal();
                    self.settle(turn, asked.call, refusal);
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/mutations/online.yaml, Barrier, Offline
    fn send_deferred(&mut self, turn: &mut Turn<'_>, open: bool, deployed: Deployed) {
        if !open {
            self.hosted.placing.clear();
        }
        if self.hosted.deferred.is_empty() {
            return;
        }
        // docs/spec/mutations/online.yaml, Offline
        if !open || matches!(deployed, Deployed::None | Deployed::Refused) {
            let (mut forwarded, mut waiting) = (Vec::new(), Vec::new());
            for (asked, barrier) in std::mem::take(&mut self.hosted.deferred) {
                // docs/spec/mutations/online.yaml, Offline
                if open && matches!(deployed, Deployed::None) && turn.out.lays(asked.call) {
                    waiting.push((asked, barrier));
                } else if asked.forward.is_some() {
                    forwarded.push(asked.call);
                } else {
                    self.hosted.mutations.push(asked);
                }
            }
            self.hosted.deferred = waiting;
            if open {
                self.calls.recall(&forwarded);
            }
            return self.unbar(&forwarded);
        }
        // docs/spec/storage/durability.md, Asked, Sent
        let unasked = self.hosted.unasked();
        let held = (turn.store, &mut turn.budget.broken);
        let read = self.hosted.read(held, &mut turn.budget.slots.low, |step| {
            #[cfg(feature = "counters")]
            storage::owed("low")?;
            let low = step.writes().next()?.map(|(seq, _)| seq.cast_signed());
            let fence = if unasked {
                Some(step.lifecycle().fence_after()?)
            } else {
                None
            };
            Ok((low, fence, step.lifecycle().fences()?.done))
        });
        let Some((low, fence, fences)) = read else {
            return;
        };
        self.hosted.asked(fence);
        let ready = self
            .hosted
            .deferred
            .iter()
            .take_while(|(asked, barrier)| {
                low.is_none_or(|low| low > *barrier) && asked.synced(fences)
            })
            .count();
        if ready == 0 {
            return;
        }
        let sent: Vec<Asked> = self
            .hosted
            .deferred
            .drain(..ready)
            .map(|(asked, _)| asked)
            .collect();
        for asked in &sent {
            self.calls.sent(asked.call);
        }
        self.hosted.mutations.extend(sent);
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(crate) fn place_hosted(
        hosted: &mut Hosted,
        store: &storage::Step<'_>,
    ) -> Result<(), StorageError> {
        if hosted.placing.is_empty() {
            return Ok(());
        }
        let writes = store.writes();
        let placed = writes.last().and_then(|last| {
            let high = last.map_or_default(storage::CommitSeq::cast_signed);
            hosted
                .placing
                .iter()
                .map(|(anchor, _)| {
                    let seq = match anchor {
                        Some(id) => writes.seq(id)?.map(storage::CommitSeq::cast_signed),
                        None => None,
                    };
                    Ok(seq.map_or(high, |seq| seq - 1))
                })
                .collect::<Result<Vec<i64>, StorageError>>()
        })?;
        // docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
        let ahead = hosted.deferred.iter();
        let ahead = ahead.take_while(|(asked, _)| asked.origin == Origin::Relaunched);
        let since = hosted.deferred.split_off(ahead.count());
        let mut deferred = std::mem::replace(&mut hosted.deferred, since);
        let mut barriers = Vec::with_capacity(placed.len());
        for ((_, placing), barrier) in std::mem::take(&mut hosted.placing).into_iter().zip(placed) {
            barriers.push((placing.call(), barrier, placing.origin()));
            if let Anchored::Deferred(asked) = placing {
                deferred.push((*asked, barrier));
            }
        }
        hosted.barriers.place(barriers.into_iter());
        deferred.sort_by_key(|(_, barrier)| *barrier);
        deferred.append(&mut hosted.deferred);
        hosted.deferred = deferred;
        hosted.stirred = true;
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(crate) fn anchor(&mut self, step: &storage::Step<'_>) -> Result<(), StorageError> {
        let writes = step.writes();
        let named = self
            .hosted
            .barriers
            .queued()
            .map(|(call, barrier, origin)| {
                let anchor = writes
                    .after(Some(barrier.cast_unsigned()))?
                    .map(|(_, record)| record.push.mutation_id);
                Ok((call, anchor, origin))
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.hosted.unplace(named);
        Ok(())
    }

    /// docs/spec/sync/reset.md, Carried; docs/spec/storage/end.md, Corrupt
    pub(crate) fn rejoin(&mut self) {
        let calls = self.hosted.rejoin();
        self.unsend(&calls);
    }

    /// docs/spec/storage/end.md, Corrupt
    pub(crate) fn unanchored(&mut self, turn: &mut Turn<'_>) {
        let unkept: Vec<CallId> = std::mem::take(&mut self.hosted.deferred)
            .into_iter()
            .map(|(asked, _)| asked.call)
            .collect();
        self.refuse_unsent(turn, &unkept, &ended());
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(crate) fn unplaced(&mut self, turn: &mut Turn<'_>) {
        let answer = crate::runs::answer_of(crate::handlers::Ran::unready().into_parts().done);
        let forwarded = self.hosted.unjoin();
        self.refuse_unsent(turn, &forwarded, &answer);
        self.place();
    }

    /// docs/spec/patterns.yaml, Subject
    fn fence_left(&mut self, turn: &mut Turn<'_>, speaks: Option<&Maker>) {
        let (sent, never): (Vec<_>, Vec<_>) = self
            .hosted
            .leave(&self.identity, speaks)
            .into_iter()
            .inspect(|(call, _)| {
                turn.out.unforward(*call);
            })
            .partition(|(_, sent)| *sent);
        let calls =
            |left: Vec<(CallId, bool)>| left.into_iter().map(|(call, _)| call).collect::<Vec<_>>();
        self.refuse_unsent(turn, &calls(sent), &crate::hosted::indeterminate());
        self.refuse_unsent(turn, &calls(never), &CoreAnswer::Left);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn refuse_unsent(
        &mut self,
        turn: &mut Turn<'_>,
        calls: &[CallId],
        answer: &CoreAnswer,
    ) {
        if calls.is_empty() {
            return;
        }
        for call in calls {
            self.settle(turn, *call, answer.clone());
        }
        self.unsend(calls);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn unsend(&mut self, calls: &[CallId]) {
        if calls.is_empty() {
            return;
        }
        let refused: BTreeSet<CallId> = calls.iter().copied().collect();
        for call in calls {
            self.calls.sent(*call);
        }
        self.hosted
            .placing
            .retain(|(_, placing)| !refused.contains(&placing.call()));
        self.unbar(calls);
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn bar(&mut self, turn: &mut Turn<'_>, call: CallId) {
        self.replication.owe();
        turn.out.track(call);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn unbar(&mut self, calls: &[CallId]) {
        if self.hosted.answered(calls) {
            self.replication.owe();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn unsent(
        &mut self,
        turn: &mut Turn<'_>,
        open: bool,
        deployed: Deployed,
        asked: &Asked,
    ) -> bool {
        let call = asked.call;
        if !open {
            let answer = unanswered(asked.sent(), turn.life.refused());
            self.settle(turn, call, answer);
            return true;
        }
        let answer = match deployed {
            // docs/spec/mutations/online.yaml, Offline
            Deployed::None if turn.out.lays(call) => return false,
            Deployed::None => undeployed(),
            Deployed::Refused => self.refusal(),
            Deployed::Reachable => return false,
        };
        self.settle(turn, call, answer);
        true
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn send_mutations(
        &mut self,
        turn: &mut Turn<'_>,
        open: bool,
        deployed: Deployed,
        speaks: Option<&Maker>,
    ) {
        let mut unsent = std::mem::take(&mut self.hosted.mutations).into_iter();
        while let Some(asked) = unsent.next() {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            if self.unsent(turn, open, deployed, &asked) {
                continue;
            }
            if !asked.goes(speaks) {
                return self.hosted.hold(asked, unsent);
            }
            // docs/spec/mutations/online.yaml, Barrier
            let asked = match self.plain(turn, &asked) {
                Plain::Sent => asked,
                Plain::Refused(refusal) => asked.refusing(refusal),
                Plain::Waits => return self.hosted.hold(asked, unsent),
            };
            let asked = if matches!(asked.args, Args::Mapped(_)) {
                asked
            } else {
                let held = (turn.store, &mut turn.budget.broken);
                let mapped = self
                    .hosted
                    .read(held, &mut turn.budget.slots.mapped, |step| {
                        #[cfg(feature = "counters")]
                        storage::owed("mapped")?;
                        map(step, asked.args())
                    });
                let Some(mapped) = mapped else {
                    return self.hosted.hold(asked, unsent);
                };
                let Some(asked) = self.map_args(turn, asked, mapped, Parked::Mutation) else {
                    continue;
                };
                asked
            };
            if let ClientState::Active(client) = &mut self.client {
                let witness = turn.out.witness(asked.call);
                client.mutation(asked, witness);
            }
        }
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/sealed.yaml, Unkeyed
    fn plain(&mut self, turn: &mut Turn<'_>, asked: &Asked) -> Plain {
        if !asked.forwards() {
            return Plain::Sent;
        }
        let seals = self.handlers.as_ref().map(|handlers| {
            handlers.declares(&asked.path) && handlers.seals(&asked.path, &asked.args().encode())
        });
        if seals == Some(false) {
            return Plain::Sent;
        }
        // docs/spec/sync/sealer.yaml, Stood
        self.stand_keys(turn);
        let Some(handlers) = &self.handlers else {
            return Plain::Waits;
        };
        let sealer = &mut self.sealer;
        let held = (turn.store, &mut turn.budget.broken);
        let keyless = self
            .hosted
            .read(held, &mut turn.budget.slots.plain, |step| {
                #[cfg(feature = "counters")]
                storage::owed("plain")?;
                Ok(handlers.keyless((step, sealer), &asked.path, asked.args()))
            });
        let Some(keyless) = keyless else {
            return Plain::Waits;
        };
        match keyless {
            Ok(true) => Plain::Sent,
            Ok(false) => Plain::Refused(remote::Refusal::Sealed),
            Err(_) if !self.reaches() => Plain::Waits,
            Err(unsealed) => match unsealed.unready {
                Some(loading) if self.calls.parks(&loading) == crate::calls::Parks::Parked => {
                    self.send_lookups();
                    Plain::Waits
                }
                _ => Plain::Refused(remote::Refusal::Unheld),
            },
        }
    }

    /// docs/spec/runtime/kernel.yaml, Mapped
    fn map_args(
        &mut self,
        turn: &mut Turn<'_>,
        asked: Asked,
        mapped: Mapped,
        park: fn(Asked) -> Parked,
    ) -> Option<Asked> {
        match mapped {
            Mapped::Ready(args) => Some(asked.with(args)),
            Mapped::Queued(row) => {
                self.hosted.park(row, park(asked));
                None
            }
            Mapped::Unmapped => {
                self.settle(turn, asked.call, unmapped());
                None
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn send_queries(&mut self, turn: &mut Turn<'_>, open: bool, deployed: Deployed) {
        if !open {
            return;
        }
        let mut unsent = std::mem::take(&mut self.hosted.unsent);
        while let Some(watch) = unsent.pop_first() {
            #[cfg(feature = "counters")]
            self.hosted.visit();
            let Some(query) = self.hosted.queries.get(&watch) else {
                continue;
            };
            match (&mut self.client, deployed) {
                (_, Deployed::None) => {
                    let at = self.watches.at();
                    turn.out.publish(
                        (turn.store, &mut turn.budget.broken, &mut self.sealer),
                        watch,
                        at,
                        Some(undeployed()),
                    );
                }
                (ClientState::Active(client), _)
                    if client.running() && self.calls.serves(&query.stand) =>
                {
                    let (path, args) = (query.path.clone(), query.args.clone());
                    let provider = crate::provider_of(&query.stand);
                    let held = (turn.store, &mut turn.budget.broken);
                    let mapped = self
                        .hosted
                        .read(held, &mut turn.budget.slots.watched, |step| {
                            #[cfg(feature = "counters")]
                            storage::owed("asked")?;
                            map(step, &args)
                        });
                    let Some(mapped) = mapped else {
                        self.hosted.unsent.insert(watch);
                        self.hosted.unsent.append(&mut unsent);
                        return;
                    };
                    match mapped {
                        Mapped::Ready(args) => client.subscribe(watch, path, args, provider),
                        Mapped::Queued(row) => self.hosted.park(row, Parked::Watch(watch)),
                        Mapped::Unmapped => {
                            let at = self.watches.at();
                            turn.out.publish(
                                (turn.store, &mut turn.budget.broken, &mut self.sealer),
                                watch,
                                at,
                                Some(unmapped()),
                            );
                        }
                    }
                }
                (_, Deployed::Refused) => {
                    let at = self.watches.at();
                    let refusal = self.refusal();
                    turn.out.publish(
                        (turn.store, &mut turn.budget.broken, &mut self.sealer),
                        watch,
                        at,
                        Some(refusal),
                    );
                }
                _ => {
                    self.hosted.unsent.insert(watch);
                }
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn refusal(&self) -> CoreAnswer {
        self.terminal().map_or_else(unreachable, crate::failed)
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    fn deployed(&self) -> Deployed {
        if !self.configured() {
            return Deployed::None;
        }
        if self.terminal().is_some() {
            return Deployed::Refused;
        }
        Deployed::Reachable
    }
}
