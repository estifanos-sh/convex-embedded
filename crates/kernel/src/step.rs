//! docs/spec/runtime/kernel.yaml, Turn

use std::sync::Arc;

use crate::broken::{self, Refusal, Took};
use crate::client::Arrived;
use crate::handlers::Handlers;
use crate::sealer::{Deployment, Stance, Withheld};
use binding::{CoreEffect, CoreInput, Reply};
use value::Time;

use remote::link::room::Moved;
use storage::{Owed, StorageError};

use super::{
    ClientState, Core, IDLE, Phase, Phased, Step, Stop, dispatch, failed, indeterminate, scheduled,
    sealer,
};

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/lifecycle.yaml, Owed
pub(super) struct Budgets {
    pub(super) admit: Owed<()>,
    pub(super) keep: Owed<()>,
    pub(super) withheld: Owed<()>,
    pub(super) wanting: Owed<()>,
    pub(super) turned: Owed<()>,
    pub(super) linked: Owed<()>,
    pub(super) present: Owed<()>,
    pub(super) flush: Owed<()>,
    pub(super) anchor: Owed<()>,
    pub(super) unit: Owed<()>,
    pub(super) posted: Owed<()>,
    pub(super) found: Owed<()>,
    pub(super) unshown: Owed<()>,
    pub(super) counted: Owed<()>,
    pub(super) driven: Owed<()>,
    pub(super) keys: Owed<()>,
    pub(super) peer_offline: Owed<()>,
    pub(super) peer_carry: Owed<()>,
    pub(super) peer_turn: Owed<()>,
    pub(super) peer_drain: Owed<()>,
    pub(super) peer_report: Owed<()>,
    pub(super) opened: Owed<()>,
    pub(super) install: Owed<()>,
    pub(super) hosted: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Decided
    pub(super) handed: Owed<()>,
    /// docs/spec/mutations/online.yaml, Barrier
    pub(super) low: Owed<()>,
    /// docs/spec/mutations/online.yaml, Barrier
    pub(super) plain: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Mapped
    pub(super) mapped: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Sessioned, Mapped
    pub(super) watched: Owed<()>,
    pub(super) stored: Owed<()>,
    pub(super) file: Owed<()>,
    /// docs/spec/runtime/kernel.yaml, Slotted
    pub(super) slot: Owed<()>,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            admit: Owed::Fresh(()),
            keep: Owed::Fresh(()),
            withheld: Owed::Fresh(()),
            wanting: Owed::Fresh(()),
            turned: Owed::Fresh(()),
            linked: Owed::Fresh(()),
            present: Owed::Fresh(()),
            flush: Owed::Fresh(()),
            anchor: Owed::Fresh(()),
            unit: Owed::Fresh(()),
            posted: Owed::Fresh(()),
            found: Owed::Fresh(()),
            unshown: Owed::Fresh(()),
            counted: Owed::Fresh(()),
            driven: Owed::Fresh(()),
            keys: Owed::Fresh(()),
            peer_offline: Owed::Fresh(()),
            peer_carry: Owed::Fresh(()),
            peer_turn: Owed::Fresh(()),
            peer_drain: Owed::Fresh(()),
            peer_report: Owed::Fresh(()),
            opened: Owed::Fresh(()),
            install: Owed::Fresh(()),
            hosted: Owed::Fresh(()),
            handed: Owed::Fresh(()),
            low: Owed::Fresh(()),
            plain: Owed::Fresh(()),
            mapped: Owed::Fresh(()),
            watched: Owed::Fresh(()),
            stored: Owed::Fresh(()),
            file: Owed::Fresh(()),
            slot: Owed::Fresh(()),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Broken
pub(super) enum Decided<T> {
    Landed(T),
    Owed,
    Broke,
    Refused(Refusal),
}

impl<T> Decided<T> {
    pub(super) fn landed(self) -> Option<T> {
        match self {
            Self::Landed(value) => Some(value),
            Self::Owed | Self::Broke | Self::Refused(_) => None,
        }
    }
}

impl Core {
    /// docs/spec/runtime/kernel.yaml, Broken
    pub(super) fn decide<T>(
        &mut self,
        slot: fn(&mut Budgets) -> &mut Owed<()>,
        work: impl FnOnce(&mut Self, &storage::Step<'_>) -> Result<T, StorageError>,
    ) -> Decided<T> {
        let owed = std::mem::replace(slot(&mut self.budgets), Owed::Fresh(()));
        let store = Arc::clone(&self.store);
        let attempt = broken::run(&store, owed.input(), self, |(), core, step| {
            work(core, step)
        });
        match self.broken.finish(broken::Asked::Nobody, owed, attempt) {
            Took::Landed((), answer) => Decided::Landed(answer),
            Took::Owed(owed) => {
                *slot(&mut self.budgets) = owed;
                Decided::Owed
            }
            Took::Refused { owed, reason } => {
                *slot(&mut self.budgets) = owed;
                Decided::Refused(reason)
            }
            Took::Answer(_) | Took::Broke => Decided::Broke,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn; docs/engineering/size.yaml, Compiles
    pub fn run(&mut self, now: Time, decoded: Vec<CoreInput<'_>>) -> Vec<u8> {
        let _turn = value::region::Turn::begin();
        self.slot.sealed = false;
        self.store.clock().write(now);
        self.outbox.spans.at(now);
        #[expect(clippy::unused_result_ok, reason = "docs/spec/storage/end.md, Turn")]
        self.store.fence_take().ok();
        self.fenced();
        self.spare();
        if let Some(failure) = self.broken.answer(false) {
            return Reply::failed(&failure);
        }
        self.write_receipts();
        let mut frames = Vec::new();
        for input in decoded {
            self.input(now, input, &mut frames);
        }
        self.prepare(now);
        #[cfg(feature = "counters")]
        self.panicked();
        let step = if self.store.gate().held() || matches!(self.phase, Phase::Closed(_)) {
            self.then(|core| core.keep(frames));
            IDLE
        } else {
            self.then(|core| core.supervise(now));
            self.then(|core| core.send_hosted(now));
            self.then(|core| {
                if core.reconciling() || core.copying() {
                    core.keep(frames);
                } else if matches!(core.client, ClientState::Active(_)) {
                    core.online(now, frames);
                } else {
                    core.offline(now, frames);
                }
            });
            self.conclude(now)
        };
        // docs/spec/runtime/kernel.yaml, Owes
        let step = if self.notice() { Step::Busy } else { step };
        self.reply(now, step)
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn prepare(&mut self, now: Time) {
        // docs/spec/storage/migration.md, Units
        if self.copying() {
            return;
        }
        self.then(|core| {
            let moved = core.peers.drive(
                &core.store,
                core.client.active().and_then(crate::client::Client::paged),
                &mut core.broken,
            );
            core.rendered(now, moved);
            core.outbox.sealer.note(&core.store, &mut core.broken);
        });
        self.then(|core| {
            core.decide(|owing| &mut owing.admit, Self::admit);
        });
        self.then(Self::reconcile);
        // docs/spec/sync/auth/partitions.yaml, Clear
        if self.reconciling() || self.clearing() {
            return;
        }
        self.then(Self::stand_keys);
        self.then(Self::hold);
        self.then(|core| core.serve_calls(now));
        self.then(|core| core.run_watches(now));
        self.then(|core| core.wake_actions(now));
        self.then(Self::stand_keys);
        self.then(|core| {
            if matches!(
                core.decide(
                    |owing| &mut owing.keep,
                    |core, step| core.outbox.sealer.keep(step)
                ),
                Decided::Landed(true)
            ) {
                core.unseal();
            }
        });
        self.then(|core| core.linked_keys(now));
    }

    /// docs/spec/storage/durability.md, Asked, Sent
    fn fenced(&mut self) -> bool {
        let returned = self.outbox.fenced(self.store.fences());
        if returned {
            self.hosted.settled();
        }
        returned
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Broken
    #[inline]
    fn then(&mut self, step: impl FnOnce(&mut Self)) {
        if !self.broke() {
            step(self);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/close.md, Steps
    fn broke(&self) -> bool {
        self.broken.broke() && !self.spared()
    }

    /// docs/spec/runtime/kernel.yaml, Broken, Freed; docs/spec/storage/end.md, Unknown
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn refuse_calls(&mut self, now: Time) {
        let refused = failed(&self.refused().into());
        let (served, waiters) = self.calls.serve(
            Some(&refused),
            (&self.store, &mut self.broken),
            &mut self.outbox,
        );
        let mut waiters = waiters;
        for ready in served {
            self.outbox
                .settle((&self.store, &mut self.broken), ready.call, refused.clone());
            waiters.extend(ready.waiter);
        }
        self.refuse_hosted();
        self.answer_waiters(now, waiters);
    }

    /// docs/spec/sync/peers.yaml, Replaced
    pub(super) fn down(&mut self, now: Time) {
        let moved = self.peers.down(&self.store, &mut self.broken);
        self.rendered(now, moved);
    }

    /// docs/spec/sync/peers.yaml, Committed, Ranked
    pub(super) fn rendered(&mut self, now: Time, moved: Moved) -> bool {
        let rendered = !moved.is_empty();
        match &mut self.client {
            ClientState::Active(client) => {
                client.placed(
                    now,
                    moved,
                    (
                        &self.store,
                        &mut self.outbox,
                        &mut self.watches,
                        &mut self.broken,
                    ),
                );
            }
            ClientState::Idle(_) => {
                self.watches
                    .paired(moved.paired.iter().map(String::as_str), &mut self.outbox);
                self.watches
                    .placed(&moved.rows, &mut self.outbox, &mut self.broken);
            }
        }
        rendered
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn offline(&mut self, now: Time, frames: Vec<Arrived<'_>>) {
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        self.broken
            .read(&self.store, &mut self.budgets.peer_offline, |store| {
                self.peers.offline(store)
            });
        // docs/spec/runtime/kernel.yaml, Driven, Reopened; docs/spec/files/upload.yaml, Answer
        for (op, answer) in operations.answers() {
            let reply = answer
                .as_ref()
                .map(|reply| (reply.status, reply.body.as_str()))
                .map_err(String::as_str);
            let settled =
                self.broken.read(
                    &self.store,
                    &mut self.budgets.posted,
                    |step| match operations.uploaded(step, now, op, reply) {
                        Ok(()) => Ok(Ok(())),
                        Err(remote::RemoteError::Storage(error)) => Err(error),
                        Err(other) => Ok(Err(other)),
                    },
                );
            match settled {
                Some(Ok(())) => {}
                Some(Err(other)) => {
                    self.broken.fail(other.into());
                    break;
                }
                None => break,
            }
        }
        self.keep(frames);
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn online(&mut self, now: Time, frames: Vec<Arrived<'_>>) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let store = &*self.store;
        let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None, None);
        self.watches.write(&lens, client, &mut self.broken);
        client.list(now, self.peers.listing(), &mut self.watches);
        client.home(now, self.peers.rooms.asks(), &mut self.watches);
        client.keyed(now, self.slot.told(), &mut self.watches);
        let sealer = &mut self.outbox.sealer;
        let shared = (self.broken).read(&self.store, &mut self.budgets.withheld, |step| {
            sealer.withheld(step)
        });
        if let Some(withheld) = shared {
            client.share(
                now,
                (withheld, None),
                (store, &mut self.outbox, &mut self.watches, &mut self.broken),
            );
        }
        let wanting = (self.broken).read(&self.store, &mut self.budgets.wanting, |step| {
            step.fields().wanting()
        });
        if wanting == Some(true) {
            client.wanted(now, &mut self.watches);
        }
        client.keyrings(
            now,
            (store, &mut self.outbox, &mut self.watches, &mut self.broken),
        );
        client.run(
            now,
            (store, &mut self.outbox, &mut self.watches, &mut self.broken),
            frames,
        );
        self.peers.moved(client.listed());
        // docs/spec/sync/keys.yaml, Held
        let (sealer, sealing) = (&mut self.outbox.sealer, &mut self.sealing);
        let mut answered = false;
        let turned = (self.broken).read(&self.store, &mut self.budgets.turned, |step| {
            let answers = client.keyring_answers();
            answered |= !answers.is_empty();
            sealer.turn(step, sealing, answers)
        });
        // docs/spec/storage/end.md, Reopen; docs/spec/sync/remote.yaml, Ended
        if self.store.ended() {
            drop(client.keyring_answers());
        }
        // docs/spec/sync/keys.yaml, Withheld
        if let Some(withheld) = shared {
            let sealer = &mut self.outbox.sealer;
            let again = (self.broken).read(&self.store, &mut self.budgets.withheld, |step| {
                sealer.withheld(step)
            });
            if let Some(now_withheld) = again.filter(|again| *again != withheld) {
                // docs/spec/sync/keys.yaml, Borne
                client.keyrings(
                    now,
                    (store, &mut self.outbox, &mut self.watches, &mut self.broken),
                );
                client.share(
                    now,
                    (now_withheld, None),
                    (store, &mut self.outbox, &mut self.watches, &mut self.broken),
                );
            }
        }
        // docs/spec/storage/outbox.md, Hidden
        if answered && self.watches.hiding() {
            client.relist(
                now,
                (store, &mut self.outbox, &mut self.watches, &mut self.broken),
            );
        }
        self.online_landed(now, turned == Some(true));
        self.paced();
    }

    /// docs/spec/storage/outbox.md, Hidden
    fn paced(&mut self) {
        let ClientState::Active(client) = &self.client else {
            return;
        };
        if self.watches.hiding() {
            let liftable = self.outbox.sealer.liftable(&self.store);
            self.watches.paced(client.paced(liftable), &mut self.outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn; docs/spec/sync/keys.yaml, Held
    #[inline(never)]
    fn online_landed(&mut self, now: Time, turned: bool) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let store = &*self.store;
        let (peers, sealing, outbox) = (&mut self.peers, &mut self.sealing, &mut self.outbox);
        let linked = (self.broken).read(&self.store, &mut self.budgets.linked, |step| {
            peers.keyrings(step, sealing, outbox)
        });
        let linked = linked.is_some_and(|(linked, moved)| {
            client.placed(
                now,
                moved,
                (store, &mut self.outbox, &mut self.watches, &mut self.broken),
            );
            linked
        });
        let keyed = turned || linked;
        if keyed {
            self.outbox.unsealed((&self.store, &mut self.broken));
            self.calls.landed();
            self.hosted.keyed();
            // docs/spec/fields/sealed.yaml, Served
            if self.outbox.sealer.file_waited() {
                let rereads = self.watches.reread(None, &mut self.outbox);
                self.tally.reread(rereads);
            }
        }
        let lens = dispatch::lens(
            self.handlers.as_ref(),
            &self.calls,
            Some(&*client),
            self.urls.directory(),
        );
        self.watches.took(&lens, &mut self.outbox, &mut self.broken);
        self.watches.report(&mut self.outbox);
        let moved = self.peers.land(&self.store, client, &mut self.broken);
        client.placed(
            now,
            moved,
            (store, &mut self.outbox, &mut self.watches, &mut self.broken),
        );
        let peers = &mut self.peers;
        let carrying = (self.broken).read(&self.store, &mut self.budgets.peer_carry, |store| {
            peers.carry(store, client, &self.replication)
        });
        if let Some(carrying) = carrying.filter(|carrying| !carrying.is_empty()) {
            client.carry(
                now,
                carrying,
                (store, &mut self.outbox, &mut self.watches, &mut self.broken),
            );
        }
        // docs/spec/mutations/online.yaml, Woken
        if client.woken_moved() {
            self.calls.landed();
        }
        let (report, looked) = (client.report(), client.looked());
        self.supervised(now, report, looked);
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/fields/sealed.yaml, Looked
    fn supervised(
        &mut self,
        now: Time,
        report: crate::client::Report,
        looked: Vec<crate::client::Looked>,
    ) {
        let down = (report.tick.as_ref()).is_some_and(|tick| tick.connected == Some(false));
        self.reported(now, report);
        self.looked(looked);
        if down {
            self.down(now);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn conclude(&mut self, now: Time) -> Step {
        self.then(|core| {
            if !core.copying() {
                core.decide(|owing| &mut owing.admit, Self::admit);
            }
        });
        self.then(|core| core.settled_turn(now));
        let clearing = self.clearing();
        self.then(Self::serve);
        if self.phase == Phase::Open && !self.reconciling() && !self.copying() {
            // docs/spec/sync/sealer.yaml, Needed
            self.then(Self::stand_keys);
            self.then(|core| core.expire_jobs(now));
            self.then(|core| core.run_job(now));
            self.then(|core| core.run_watches(now));
        }
        // docs/spec/runtime/kernel.yaml, Freed, Reopened; docs/spec/files/upload.yaml, Answer
        self.then(|core| {
            if core.calls.quiet()
                && (core.hosted.quiet() || core.carrying())
                && !core.handlers.as_ref().is_some_and(Handlers::running)
                && matches!(&core.client, ClientState::Idle(operations)
                    if !operations.posting()
                        || matches!(core.phase, Phase::Halted(Stop::Reopen { .. })))
            {
                core.fence();
            }
        });
        let mut step = IDLE;
        self.then(|core| step = core.step(now));
        // docs/spec/runtime/kernel.yaml, Owes
        if clearing && !self.clearing() && self.phase == Phase::Open {
            Step::Busy
        } else {
            step
        }
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/files/upload.yaml, Answer
    pub(super) fn fence(&mut self) {
        if let Phase::Halted(stop) = self.phase {
            self.moves(Phased::Drained);
            if matches!(stop, Stop::Close { .. }) {
                self.outbox.end_replays(
                    (&self.store, &mut self.broken),
                    &failed(&indeterminate().into()),
                );
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/peers.yaml, Keyrings
    fn linked_keys(&mut self, now: Time) {
        let (peers, sealing, outbox) = (&mut self.peers, &mut self.sealing, &mut self.outbox);
        let linked = (self.broken).read(&self.store, &mut self.budgets.linked, |step| {
            peers.keyrings(step, sealing, outbox)
        });
        if let Some((linked, moved)) = linked {
            self.rendered(now, moved);
            if linked {
                self.unseal();
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed, Served
    fn unseal(&mut self) {
        self.outbox.unsealed((&self.store, &mut self.broken));
        self.calls.landed();
        self.hosted.keyed();
        if self.outbox.sealer.file_waited() {
            let rereads = self.watches.reread(None, &mut self.outbox);
            self.tally.reread(rereads);
        }
    }

    pub(super) fn stand_keys(&mut self) {
        let seed = self.slot.seed(&self.store);
        let mut left = Vec::new();
        let loaded = self.outbox.sealer.stand(
            &self.store,
            (&mut self.broken, &mut self.budgets.keys),
            seed,
            self.calls.changes(),
            &mut |withheld| left.push(withheld),
        );
        for withheld in left {
            match withheld {
                Withheld::Publish { watch, .. } => self.watches.unshown(watch),
                Withheld::Settle { call, answer } => self.outbox.delivered(call, answer),
            }
        }
        if let Some(failure) = self.slot.seedless(&self.store) {
            self.outbox.sealer.seedless(failure);
        }
        // docs/spec/fields/sealed.yaml, Unkeyed
        let unslotted = self.slot.refused(&self.store) && self.outbox.sealer.unslotted();
        let reached = self.reach_keys();
        if loaded || reached || unslotted {
            self.unseal();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    fn reach_keys(&mut self) -> bool {
        let keying = self.slot.answering(&self.store);
        // docs/spec/sync/sealer.yaml, Needed, Stood
        let deployment = match (self.reaches(), self.replication.attached()) {
            (false, _) => Deployment::Unreached,
            (true, false) => Deployment::Reached,
            (true, true) => Deployment::Identified,
        };
        self.outbox.sealer.reached(Stance { deployment, keying })
    }

    /// docs/spec/runtime/kernel.yaml, Owes; docs/spec/sync/keys.yaml, Recovery, Unlocked; docs/spec/storage/maintenance.md, Unit
    #[inline(never)]
    pub(super) fn recovery(&mut self) -> bool {
        let mut rooting = false;
        match self.outbox.sealer.recovery_wanted() {
            Some(wanted @ (sealer::Wanted::Mint(root) | sealer::Wanted::Show(root))) => {
                let mint = matches!(wanted, sealer::Wanted::Mint(_));
                let code = self.slot.recover(
                    &root,
                    mint,
                    &self.store,
                    &mut self.sealing,
                    &mut self.outbox,
                );
                rooting = self.outbox.sealer.slotted(&root, code);
            }
            Some(sealer::Wanted::Renew(root)) => {
                self.slot.renew(&root, &mut self.outbox);
                rooting = self.outbox.sealer.slotted(&root, None);
            }
            Some(sealer::Wanted::Leave) => self.slot.leave(&mut self.outbox),
            None => {}
        }
        let mut shares = sealer::Shares::default();
        let sealer = &mut self.outbox.sealer;
        (self.broken).read(&self.store, &mut self.budgets.present, |step| {
            sealer.present(step, &mut shares)
        });
        for (link, token) in shares.0 {
            self.outbox.effect(&CoreEffect::Share { link, token });
        }
        if !self.outbox.sealer.restated() {
            return rooting;
        }
        let change = binding::WatchChange {
            tables: vec![sealer::KEYS.to_owned()],
            rows: Vec::new(),
        };
        self.watches.commit(&change, &mut self.outbox);
        self.calls.landed();
        self.hosted.keyed();
        rooting || self.watches.owing() || self.calls.owed()
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Owes
    #[inline(never)]
    fn turn_peers(&mut self, now: Time) -> bool {
        let mut busy = false;
        self.slot.stand(
            &self.store,
            (&mut self.broken, &mut self.budgets.slot),
            &mut self.sealing,
            &mut self.outbox,
        );
        self.outbox.marker(self.slot.marker(&self.store));
        // docs/spec/runtime/kernel.yaml, Turn
        if self.reach_keys() {
            self.outbox.unsealed((&self.store, &mut self.broken));
            self.calls.landed();
            self.hosted.keyed();
        }
        if self.recovery() {
            busy = true;
        }
        let turned = self
            .decide(
                |budgets| &mut budgets.peer_turn,
                |core, step| {
                    core.peers.turn(
                        now,
                        (&core.store, step),
                        &core.slot,
                        // docs/spec/runtime/kernel.yaml, Listened
                        core.replication.runtime().map(|(contract, named)| {
                            let installed = core.handlers.as_ref().map(|pack| pack.hashes().0);
                            (contract, installed.unwrap_or(named))
                        }),
                        (
                            &mut core.outbox,
                            core.client.active().and_then(crate::client::Client::paged),
                        ),
                    )
                },
            )
            .landed();
        // docs/spec/runtime/kernel.yaml, Broken
        let turned = turned.and_then(|listed| {
            self.decide(
                |budgets| &mut budgets.peer_drain,
                |core, step| core.peers.drain(step, &mut core.outbox),
            )
            .landed()
            .map(|moved| (listed, moved))
        });
        self.decide(
            |budgets| &mut budgets.peer_report,
            |core, step| core.reports.turn(step, &mut core.peers, &mut core.outbox),
        );
        let turned = turned.map(|(listed, moved)| (listed, self.rendered(now, moved)));
        match turned {
            // docs/spec/runtime/kernel.yaml, Owes
            Some((true, _)) if matches!(self.client, ClientState::Active(_)) => busy = true,
            Some((_, rendered)) if rendered || self.outbox.sealer.keyed() => {
                busy = true;
            }
            Some(_) | None => {}
        }
        busy
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Slotted
    #[inline(never)]
    pub(super) fn reply(&mut self, now: Time, mut step: Step) -> Vec<u8> {
        self.spare();
        // docs/spec/runtime/kernel.yaml, Broken
        let outbox = &mut self.outbox;
        (self.broken).read(&self.store, &mut self.budgets.flush, |step| {
            outbox.flush(step)
        });
        self.release_firsts();
        self.coordinate();
        self.then(|core| {
            // docs/spec/runtime/kernel.yaml, Dispatched
            let waits = core.routing() || core.copying();
            if core.phase == Phase::Open && !waits && core.turn_peers(now) {
                step = Step::Busy;
            }
        });
        // docs/spec/runtime/kernel.yaml, Broken, Owes
        if let ClientState::Active(client) = &mut self.client {
            if let Some(error) = client.unread() {
                let owed = std::mem::replace(&mut self.budgets.driven, Owed::Fresh(()));
                if let Some(again) = self.broken.owe(owed, error) {
                    self.budgets.driven = again;
                }
            } else if !client.owed() {
                self.budgets.driven = Owed::Fresh(());
            }
        }
        // docs/spec/storage/end.md, Unknown
        if self.broke() {
            self.refuse_calls(now);
        }
        // docs/spec/runtime/kernel.yaml, Broken, Owes
        let outbox = &mut self.outbox;
        (self.broken).read(&self.store, &mut self.budgets.flush, |step| {
            outbox.flush(step)
        });
        self.floored();
        if let Some(unread) = self.broken.turned() {
            self.outbox.effect(&CoreEffect::Trace {
                span: "store.read".to_owned(),
                failure: unread,
            });
            step = Step::Busy;
        }
        // docs/spec/storage/durability.md, Asked
        if let Some(fence) = self.store.fence_hand() {
            self.syncer.sync(fence);
            // docs/spec/storage/end.md, Turn; docs/spec/storage/maintenance.md, Called
            if self.store.fence_take().unwrap_or(false) {
                step = Step::Busy;
            }
            // docs/spec/storage/durability.md, Sent
            let sends = matches!(&self.client, ClientState::Active(client) if client.syncing());
            if self.fenced() && (sends || self.hosted.owes(self.calls.changes())) {
                step = Step::Busy;
            }
        }
        #[cfg(feature = "counters")]
        let released = storage::Phase::enter("reply release");
        let effects = self.outbox.release();
        #[cfg(feature = "counters")]
        drop(released);
        #[cfg(feature = "counters")]
        let _encode = storage::Phase::enter("reply encode");
        if let Some(error) = self.broken.answer(!effects.is_empty()) {
            return Reply::failed(&error);
        }
        // docs/spec/runtime/kernel.yaml, Owes
        if self.broken.owed() {
            step = Step::Busy;
        }
        let mut out = Reply::ok(10 + effects.len() + self.slot.owed());
        match step {
            Step::Busy => {
                out.bool(true);
                out.bool(false);
            }
            Step::Idle { wake } => {
                out.bool(false);
                out.bool(wake.is_some());
                if let Some(wake) = wake {
                    out.f64(wake.at);
                }
            }
        }
        out.raw(&effects);
        self.slot.release(&mut out);
        out.finish()
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    fn spare(&mut self) {
        if self.spared() {
            self.broken.clear();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/close.md, Steps
    fn spared(&self) -> bool {
        self.ending() || !self.is_open() && self.broken.is(&self.refused().into())
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.slot.sealed
    }

    /// docs/spec/runtime/kernel.yaml, Owes
    #[inline(never)]
    pub(super) fn step(&mut self, now: Time) -> Step {
        if self.phase == Phase::Fenced(Stop::Reopen { emptied: true }) {
            self.rejoin();
            match self.decide(|owing| &mut owing.anchor, Self::anchor) {
                Decided::Landed(()) => {}
                Decided::Refused(Refusal::Ended) => self.unanchored(),
                Decided::Refused(Refusal::Closed) => return IDLE,
                Decided::Owed | Decided::Broke => return Step::Busy,
            }
        }
        // docs/spec/runtime/kernel.yaml, Owes
        let unwritten = self.watches.owing() && !self.ending()
            || self.phase == Phase::Open && (self.reconciling() || !self.landings.is_empty())
            || self.calls.owed()
            || self.hosted.owes(self.calls.changes()) && (self.is_open() || !self.carrying())
            || matches!(&self.client, ClientState::Active(client) if client.owed() || !client.ended()
                && self.watches.unwritten())
            || self.startable(now)
            || self.pulling();
        // docs/spec/runtime/kernel.yaml, Owes
        match self.advance(now) {
            Decided::Refused(Refusal::Ended) if self.notice() => Step::Busy,
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(_)
                if matches!(self.phase, Phase::Closed(_)) =>
            {
                IDLE
            }
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(Refusal::Ended) if unwritten => {
                Step::Busy
            }
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(Refusal::Ended)
                if self.phase == Phase::Open =>
            {
                Step::Idle {
                    wake: self.wake(now),
                }
            }
            // docs/spec/runtime/kernel.yaml, Owes
            Decided::Landed(Step::Idle { .. }) | Decided::Refused(_)
                if matches!(self.phase, Phase::Halted(_)) =>
            {
                Step::Idle {
                    wake: self
                        .handlers
                        .as_ref()
                        .and_then(Handlers::wake)
                        .map(|at| scheduled(at.on(now))),
                }
            }
            Decided::Landed(step) => step,
            Decided::Refused(Refusal::Closed | Refusal::Ended) => IDLE,
            Decided::Owed | Decided::Broke => Step::Busy,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/contracts.yaml, Derived
    #[must_use]
    pub const fn unread() -> &'static str {
        "the replication driver ended"
    }
}
