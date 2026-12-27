//! docs/spec/runtime/kernel.yaml, Stored, Fenced; docs/spec/storage/outbox.md, Reconcile; docs/spec/storage/end.md, Sync, Watches

use std::collections::VecDeque;

use binding::{CoreAnswer, Failure};
use storage::{Batch, Carried, Opened, Owed, Requeued, Restored, StorageError};

use crate::broken::{Refusal, Took};
use crate::calls::CallId;
use crate::handlers::Handlers;
use crate::hosted::Hosted;
use crate::life::Life;
use crate::open::Open;
use crate::outbox::Outbox;
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/end.md, Sync, Watches
#[derive(Default)]
pub(crate) struct Carrier {
    pub(crate) reconcile: Reconcile,
    /// docs/spec/storage/end.md, Sync
    pub(crate) unread: Option<Unread>,
    /// docs/spec/storage/end.md, Watches
    pub(crate) recovered: Vec<Recovered>,
    /// docs/spec/sync/reset.md, Carried
    pub(crate) reopen: Reopen,
}

/// docs/spec/storage/end.md, Sync
pub(crate) struct Unread {
    pub(crate) held: Vec<Unsettled>,
    pub(crate) unsure: storage::Unsure,
}

/// docs/spec/storage/end.md, Watches
pub(crate) struct Recovered {
    pub(crate) call: CallId,
    pub(crate) value: Vec<u8>,
    pub(crate) pushed: Option<String>,
}

/// docs/spec/storage/end.md, Sync
pub(crate) enum Unsettled {
    Flush(u32),
    Run(CallId, Vec<u8>, Option<String>),
}

/// docs/spec/sync/auth/switch.yaml, `PartitionedLane`; docs/spec/sync/reset.md, Carried
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Reopen {
    Held,
    #[default]
    Judged,
}

/// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile
#[derive(Default)]
pub(crate) enum Reconcile {
    #[default]
    Idle,
    Owed {
        partition: String,
        step: Owed<Carry>,
    },
}

/// docs/spec/storage/outbox.md, Reconcile
pub(crate) enum Carry {
    Requeue,
    Replay(Replays),
    Land,
    Open,
    Restore(Box<Opened>),
    Shelve(Box<Opened>),
    Place,
}

/// docs/spec/storage/outbox.md, Reconcile, Replay
pub(crate) struct Replays {
    left: VecDeque<Carried>,
    /// docs/spec/mutations/online.yaml, Offline
    placed: Vec<(
        Carried,
        storage::Forward,
        (storage::Forwarded, storage::Witness),
    )>,
}

pub(crate) enum Landed {
    Carried(Requeued),
    Done,
    /// docs/spec/storage/outbox.md, Reconcile
    Replayed(bool),
    /// docs/spec/storage/outbox.md, Forwarded, Reconcile
    Placed(storage::Forward, (storage::Forwarded, storage::Witness)),
    Opened(Option<Box<Opened>>),
    Batch(Batch),
    Shelved(Restored),
}

/// docs/spec/storage/outbox.md, Reconcile
fn carried(
    carry: &Carry,
    (handlers, hosted, waiting): (Option<&mut Handlers>, &mut Hosted, &Outbox),
    step: &storage::Step<'_>,
) -> Result<Landed, StorageError> {
    let outbox = step.lifecycle().outbox();
    match carry {
        Carry::Requeue => {
            let live: Vec<&str> = waiting
                .durable()
                .into_iter()
                .filter(|durable| !hosted.rejoins(durable))
                .collect();
            outbox.carry(&live, &waiting.giving()).map(Landed::Carried)
        }
        Carry::Replay(replaying) => {
            let (Some(handlers), Some(call)) = (handlers, replaying.left.front()) else {
                return Ok(Landed::Replayed(false));
            };
            // docs/spec/storage/outbox.md, Forwarded, Reconcile
            if let storage::Outcome::Forwarded(forward) = &call.outcome {
                let barrier = step
                    .writes()
                    .last()?
                    .map_or_default(storage::CommitSeq::cast_signed);
                let forwarded = storage::Forwarded { barrier };
                let witness = outbox.placed(&call.id, &forwarded)?;
                return Ok(Landed::Placed(forward.clone(), (forwarded, witness)));
            }
            outbox
                .replay(handlers.replayed(call)?)
                .map(Landed::Replayed)
        }
        Carry::Land => {
            outbox.carried()?;
            outbox.land().map(|()| Landed::Done)
        }
        Carry::Open => outbox
            .open()
            .map(|opened| Landed::Opened(opened.map(Box::new))),
        Carry::Restore(restoring) => outbox.restore(restoring).map(Landed::Batch),
        Carry::Shelve(restoring) => outbox.shelve(restoring).map(Landed::Shelved),
        Carry::Place => Open::place_hosted(hosted, step).map(|()| Landed::Done),
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Stored; docs/spec/storage/outbox.md, Reconcile;
    /// docs/engineering/lexicon.yaml, Outbox
    pub(crate) fn carry(&mut self, turn: &mut Turn<'_>) {
        if self.handlers.is_some() {
            turn.out.acks.open(self.calls.partition());
            self.carry.reconcile = Reconcile::Owed {
                partition: self.calls.partition().to_owned(),
                step: Owed::Fresh(Carry::Requeue),
            };
        }
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(crate) fn place(&mut self) {
        self.carry.reconcile = Reconcile::Owed {
            partition: self.calls.partition().to_owned(),
            step: Owed::Fresh(Carry::Place),
        };
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Broken; docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn reconcile(&mut self, turn: &mut Turn<'_>) {
        if !turn.life.is_open() {
            return;
        }
        loop {
            let (partition, owed) = match std::mem::take(&mut self.carry.reconcile) {
                Reconcile::Idle => return,
                Reconcile::Owed { partition, step } => (partition, step),
            };
            if partition != self.calls.partition() {
                return;
            }
            if matches!(owed.input(), Carry::Replay(_)) && self.handlers.is_none() {
                self.carry.reconcile = Reconcile::Owed {
                    partition,
                    step: owed,
                };
                return;
            }
            let took = turn.budget.broken.step(
                turn.store,
                owed,
                &mut (&mut self.handlers, &mut self.hosted, &*turn.out),
                |carry, (handlers, hosted, waiting), step| {
                    carried(carry, (handlers.as_mut(), hosted, waiting), step)
                },
            );
            let next = match took {
                Took::Landed(carry, landed) => match self.carry_landed(turn, carry, landed) {
                    Some(next) => next,
                    None => return,
                },
                Took::Owed(step) => {
                    self.carry.reconcile = Reconcile::Owed { partition, step };
                    return;
                }
                Took::Refused { owed: step, reason } => {
                    self.carry.reconcile = Reconcile::Owed { partition, step };
                    if reason == Refusal::Ended {
                        self.notice(turn);
                    }
                    return;
                }
                Took::Answer(_) | Took::Broke => return,
            };
            self.carry.reconcile = Reconcile::Owed {
                partition,
                step: Owed::Fresh(next),
            };
        }
    }

    /// docs/spec/runtime/kernel.yaml, Stored, Owes
    pub(crate) const fn reconciling(&self, life: &Life) -> bool {
        life.is_open() && !matches!(self.carry.reconcile, Reconcile::Idle)
    }

    /// docs/spec/mutations/online.yaml, Offline; docs/spec/runtime/tabs.yaml, Suspended
    pub(crate) fn relaunched(
        &mut self,
        turn: &mut Turn<'_>,
        waiting: Vec<(
            Carried,
            storage::Forward,
            (storage::Forwarded, storage::Witness),
        )>,
    ) {
        let partition = self.calls.partition().to_owned();
        for (call, (durable, witness), request) in self.hosted.relaunch(&partition, waiting) {
            self.bar(turn, call);
            if let Some(replay) = &request.replay {
                self.tabs
                    .scope
                    .relaunched(call, crate::hosted::kept(replay));
            }
            if matches!(call, CallId::Relaunched(_)) {
                turn.out.reopen(call, durable, witness);
            }
            // docs/spec/fields/sealed.yaml, Quoted
            if self.quotes(&request) {
                turn.out.seal(call);
            }
            let replicated = self.replicated(&request);
            self.calls.carried(call, request, (None, replicated));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked, Reconcile
    pub(crate) fn reload(&mut self, turn: &mut Turn<'_>, loading: Vec<(Carried, storage::Waited)>) {
        let (mut reloaded, mut regated) = (Vec::new(), Vec::new());
        for (carried, waited) in loading {
            let given = turn.out.given(&carried.id);
            let account = given.and_then(|given| given.account.clone());
            let (args, stand) = given.map_or_else(
                || (carried.args.encode(), binding::Stand::Any),
                |given| (given.args.clone(), given.stand.clone()),
            );
            // docs/spec/runtime/tabs.yaml, Receipt
            let (receipt, gated) = match carried.outcome {
                storage::Outcome::Parked(receipt) => (receipt, account.map(Some)),
                storage::Outcome::Gated {
                    receipt,
                    account: named,
                } => (
                    receipt,
                    Some(
                        named
                            .map(|(issuer, subject)| {
                                crate::calls::Account::Named(crate::identity::Subject::new(
                                    issuer, subject,
                                ))
                            })
                            .or(account),
                    ),
                ),
                _ => continue,
            };
            let call = self.hosted.relaunched();
            turn.out
                .relaid(call, carried.id, carried.args, waited.witness);
            if let Some(landed) = waited.landed.and_then(|landed| u64::try_from(landed).ok()) {
                turn.out.acks.named(call, landed, true);
            }
            if let Some(receipt) = &receipt {
                self.tabs.scope.relaunched(call, receipt.clone());
            }
            let request = binding::CallRequest {
                kind: binding::CallKind::Mutation,
                name: carried.path,
                args,
                stand,
                internal: false,
                replay: receipt.map(|(mutation_id, owner)| storage::RunCall {
                    mutation_id,
                    owner,
                    carried: true,
                }),
                job: None,
                landed: waited.landed,
            };
            let arrival = self.calls.relaunching();
            match gated {
                Some(account) => regated.push(((call, request, account), arrival, true)),
                None => reloaded.push((call, request, arrival)),
            }
        }
        self.calls.reload(reloaded);
        self.calls.regate(
            regated,
            &self.identity.named(),
            (turn.store, &mut turn.budget.broken),
            turn.out,
        );
        self.renamed(turn);
    }

    /// docs/spec/storage/outbox.md, Reconcile, Replay
    pub(crate) fn replays_left(&mut self, turn: &mut Turn<'_>, replaying: Replays) -> Carry {
        if !replaying.left.is_empty() {
            return Carry::Replay(replaying);
        }
        self.relaunched(turn, replaying.placed);
        self.unrejoined(turn);
        Carry::Land
    }

    /// docs/spec/storage/end.md, Corrupt; docs/spec/storage/outbox.md, Damaged
    pub(crate) fn unrejoined(&mut self, turn: &mut Turn<'_>) {
        for call in self.hosted.unread(self.calls.partition()) {
            self.settle(turn, call, crate::hosted::indeterminate());
        }
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn carry_landed(
        &mut self,
        turn: &mut Turn<'_>,
        carry: Carry,
        landed: Landed,
    ) -> Option<Carry> {
        Some(match (carry, landed) {
            (Carry::Requeue, Landed::Carried(requeued)) => {
                self.rows_kept(requeued.filed);
                self.cut_told(turn, &requeued.cut);
                for durable in &requeued.gone {
                    turn.out.ungive(durable);
                }
                for client in turn.out.acks.adopt(requeued.named) {
                    if self.tabs.scope.attend(&client) {
                        turn.out.effect(&binding::CoreEffect::Attend { client });
                    }
                }
                // docs/spec/mutations/online.yaml, Offline
                self.relaunched(turn, requeued.waiting);
                self.reload(turn, requeued.loading);
                turn.out.acks.reconciled();
                self.floored(turn);
                // docs/spec/storage/outbox.md, Hidden
                let mut hidden = requeued.replayed;
                hidden.extend(
                    requeued
                        .replays
                        .iter()
                        .map(|replay| (replay.id.clone(), replay.tables())),
                );
                self.watches.hide(hidden);
                if requeued.replays.is_empty() {
                    self.unrejoined(turn);
                    Carry::Land
                } else {
                    self.replication.owe();
                    Carry::Replay(Replays {
                        left: requeued.replays.into(),
                        placed: Vec::new(),
                    })
                }
            }
            (Carry::Replay(mut replaying), Landed::Placed(forward, forwarded)) => {
                if let Some(call) = replaying.left.pop_front() {
                    replaying.placed.push((call, forward, forwarded));
                }
                self.replays_left(turn, replaying)
            }
            (Carry::Replay(mut replaying), Landed::Replayed(queued)) => {
                self.replication.owe();
                let replayed = replaying.left.pop_front().filter(|_| queued);
                #[cfg(feature = "counters")]
                self.counters.replays.extend(replayed.map(|call| call.id));
                #[cfg(not(feature = "counters"))]
                drop(replayed);
                self.replays_left(turn, replaying)
            }
            (Carry::Land, Landed::Done) => {
                // docs/spec/sync/keys.yaml, Borne
                self.sealer.requeued(
                    turn.store,
                    (&mut turn.budget.broken, &mut turn.budget.slots.keys),
                );
                Carry::Open
            }
            (Carry::Open, Landed::Opened(Some(restoring))) => Carry::Restore(restoring),
            (Carry::Open, Landed::Opened(None)) => Carry::Place,
            (Carry::Restore(mut restoring), Landed::Batch(batch)) => {
                if batch.written() > 0 {
                    self.replication.owe();
                }
                // docs/spec/sync/keys.yaml, Borne
                if batch.keyed() {
                    self.sealer.unload();
                }
                if restoring.land(batch) {
                    Carry::Shelve(restoring)
                } else {
                    Carry::Restore(restoring)
                }
            }
            (Carry::Shelve(_), Landed::Shelved(restored)) => {
                if restored.damaged > 0 {
                    turn.out.effect(&binding::CoreEffect::Trace {
                        span: "store.restore".to_owned(),
                        failure: binding::Failure::coded("EMBEDDED_STORAGE", restored.report()),
                    });
                }
                self.cut_told(turn, &restored.cut);
                Carry::Place
            }
            _ => return None,
        })
    }

    /// docs/spec/storage/migration.md, Policy; docs/spec/sync/peers.yaml, Unsigned
    pub(crate) fn cut_told(&mut self, turn: &mut Turn<'_>, cut: &[storage::CutFrames]) {
        for cut in cut {
            let framed = remote::link::room::Principal::framed(&cut.room, &cut.header);
            if let Some(principal) = framed {
                let cut_call = (principal, cut.mutation_id.as_str());
                self.peers.settled(turn.store, cut_call, (true, &cut.rooms));
            }
        }
    }

    /// docs/spec/storage/end.md, Sync
    pub(crate) fn unsettle(&mut self, turn: &mut Turn<'_>, held: Unsettled) {
        if let Some(unread) = self.carry.unread.as_mut() {
            return unread.held.push(held);
        }
        let Some(unsure) = turn.store.unsure() else {
            return self.settle_held(turn, held, &Err(crate::indeterminate()));
        };
        self.carry.unread = Some(Unread {
            held: vec![held],
            unsure,
        });
    }

    /// docs/spec/storage/end.md, Sync
    pub(crate) fn settle_unread(&mut self, turn: &mut Turn<'_>) {
        let Some(Unread { held, unsure }) = self.carry.unread.take() else {
            return;
        };
        let read = if turn.store.ended() {
            Err(crate::indeterminate())
        } else {
            match turn.store.reaches(unsure) {
                storage::Survived::Whole => Ok(()),
                storage::Survived::Lost => Err(StorageError::unlaid()),
                storage::Survived::Mixed => Err(StorageError::unsure()),
            }
        };
        for held in held {
            self.settle_held(turn, held, &read);
        }
    }

    /// docs/spec/storage/end.md, Watches; docs/spec/queries/watches.yaml, Landed
    pub(crate) fn recover(&mut self, turn: &mut Turn<'_>) {
        if self.carry.recovered.is_empty() || turn.life.is_open() && self.routing() {
            return;
        }
        let open = turn.life.is_open();
        let at = if open {
            self.watches.reread(None);
            self.watches.sequence()
        } else {
            0
        };
        for Recovered {
            call,
            value,
            pushed,
        } in std::mem::take(&mut self.carry.recovered)
        {
            let answer = CoreAnswer::Returned { value };
            if open {
                let on = crate::outbox::On::Device(pushed);
                let store = (turn.store, &mut turn.budget.broken, &mut self.sealer);
                turn.out.settle_at(store, call, answer, at, on);
            } else {
                self.settle(turn, call, answer);
            }
        }
    }

    /// docs/spec/storage/end.md, Watches, Corrupt
    pub(crate) fn lose_recovered(&mut self, turn: &mut Turn<'_>) {
        for recovered in std::mem::take(&mut self.carry.recovered) {
            match recovered.pushed {
                Some(mutation) => {
                    let answer = CoreAnswer::Returned {
                        value: recovered.value,
                    };
                    turn.out.lost(mutation, recovered.call, answer);
                }
                None => self.carry.recovered.push(recovered),
            }
        }
    }

    /// docs/spec/storage/end.md, Sync
    pub(crate) fn settle_held(
        &mut self,
        turn: &mut Turn<'_>,
        held: Unsettled,
        read: &Result<(), StorageError>,
    ) {
        match (held, read) {
            (Unsettled::Flush(call), read) => {
                let answer = read.clone().map_err(Failure::from);
                turn.out.stored(call, crate::done(answer));
            }
            (Unsettled::Run(call, value, pushed), Ok(())) => {
                self.carry.recovered.push(Recovered {
                    call,
                    value,
                    pushed,
                });
                self.recover(turn);
            }
            (Unsettled::Run(call, ..), Err(error)) => {
                let answer = crate::failed(&error.clone().into());
                self.settle(turn, call, answer);
            }
        }
    }
}
