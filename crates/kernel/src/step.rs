//! docs/spec/runtime/kernel.yaml, Turn

use crate::client::Arrived;
use crate::handlers::Handlers;
use binding::{CoreEffect, CoreInput, Reply};
use value::Time;

use remote::link::room::Moved;

use super::{
    ClientState, Core, IDLE, Phase, Phased, Step, Stop, dispatch, failed, indeterminate, scheduled,
    sealer,
};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Turn; docs/engineering/size.yaml, Compiles
    pub fn run(&mut self, now: Time, decoded: Vec<CoreInput<'_>>) -> Vec<u8> {
        let _turn = value::region::Turn::begin();
        self.slot.sealed = false;
        self.store.clock().write(now);
        self.outbox.spans.at(now);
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
                if core.reconciling() {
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
        self.then(|core| {
            if let Err(error) = core.peers.reread(&core.store) {
                core.broken.unread(error);
            }
        });
        self.then(|core| {
            if let Err(error) = core.admit() {
                core.broken.unread(error);
            }
        });
        self.then(Self::reconcile);
        if self.reconciling() {
            return;
        }
        self.then(Self::stand_keys);
        self.then(Self::hold);
        self.then(|core| core.serve_calls(now));
        self.then(|core| core.run_watches(now));
        self.then(|core| core.wake_actions(now));
        self.then(Self::stand_keys);
        self.then(|core| match core.outbox.sealer.keep() {
            Ok(true) => core.unseal(),
            Ok(false) => {}
            Err(error) => core.broken.unread(error),
        });
        self.then(|core| core.linked_keys(now));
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
    pub(super) fn refuse_calls(&mut self) {
        let refused = failed(&self.refused().into());
        for ready in self.calls.serve(Some(&refused), &mut self.outbox) {
            self.outbox.settle(ready.call, refused.clone());
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn down(&mut self, now: Time) {
        match self.peers.down(&self.store) {
            Ok(moved) => {
                self.rendered(now, moved);
            }
            Err(error) => {
                self.broken.unread(error);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked
    pub(super) fn rendered(&mut self, now: Time, moved: Moved) -> bool {
        let rendered = !moved.is_empty();
        match &mut self.client {
            ClientState::Active(client) => {
                client.placed(now, moved, (&mut self.outbox, &mut self.watches));
            }
            ClientState::Idle(_) => self.watches.placed(&moved.rows, &mut self.outbox),
        }
        rendered
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn offline(&mut self, now: Time, frames: Vec<Arrived<'_>>) {
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        if let Err(error) = self.peers.offline(&self.store) {
            self.broken.unread(error);
        }
        if let Err(error) = Self::settle(&self.store, now, operations, &mut self.posted) {
            match error {
                remote::RemoteError::Storage(error) => self.broken.unread(error),
                other => self.broken.fail(other.into()),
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
        let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
        self.watches.write(&lens, client);
        client.list(now, self.peers.listing());
        client.home(now, self.peers.rooms.asks());
        let shared = match self.outbox.sealer.withheld(&self.store) {
            Ok(withheld) => {
                client.share(now, (withheld, None), (&mut self.outbox, &mut self.watches));
                Some(withheld)
            }
            Err(error) => {
                self.broken.unread(error);
                None
            }
        };
        match self.store.fields().wanting() {
            Ok(true) => client.wanted(now),
            Ok(false) => {}
            Err(error) => {
                self.broken.unread(error);
            }
        }
        let (reads, appends, reloaded) = self.outbox.sealer.wanted();
        client.keyrings(now, reads, appends, reloaded);
        client.run(now, &mut self.outbox, &mut self.watches, frames);
        self.peers.moved(client.listed());
        // docs/spec/sync/keys.yaml, Held
        let answers = client.keyring_answers();
        let turned = self.outbox.sealer.turn(&mut self.sealing, answers);
        // docs/spec/sync/keys.yaml, Ordered
        if let Some(withheld) = shared {
            match self.outbox.sealer.withheld(&self.store) {
                Ok(now_withheld) if now_withheld != withheld => {
                    client.share(
                        now,
                        (now_withheld, None),
                        (&mut self.outbox, &mut self.watches),
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    self.broken.unread(error);
                }
            }
        }
        let linked = self
            .peers
            .keyrings(&mut self.sealing, &mut self.outbox)
            .map(|(linked, moved)| {
                client.placed(now, moved, (&mut self.outbox, &mut self.watches));
                linked
            });
        let mut keyed = false;
        for moved in [turned, linked] {
            match moved {
                Ok(moved) => keyed |= moved,
                Err(error) => self.broken.unread(error),
            }
        }
        if keyed {
            self.outbox.unsealed();
            self.calls.landed();
            // docs/spec/fields/sealed.yaml, Served
            if self.outbox.sealer.file_waited() {
                let rereads = self.watches.reread(None, &mut self.outbox);
                self.tally.reread(rereads);
            }
        }
        let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, Some(&*client));
        self.watches.took(&lens, &mut self.outbox);
        self.watches.report(&mut self.outbox);
        match self.peers.land(&self.store, client) {
            Ok(moved) => {
                client.placed(now, moved, (&mut self.outbox, &mut self.watches));
            }
            Err(error) => {
                self.broken.unread(error);
            }
        }
        if let Err(error) = self.peers.carry(
            now,
            &self.store,
            client,
            (&mut self.outbox, &mut self.watches),
        ) {
            self.broken.unread(error);
        }
        let report = client.report();
        let down = (report.tick.as_ref()).is_some_and(|tick| tick.connected == Some(false));
        self.reported(now, report);
        if down {
            self.down(now);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    fn conclude(&mut self, now: Time) -> Step {
        self.then(|core| {
            if let Err(error) = core.admit() {
                core.broken.unread(error);
            }
        });
        self.then(|core| core.settled_turn(now));
        self.then(Self::serve);
        if self.phase == Phase::Open && !self.reconciling() {
            self.then(|core| core.expire_jobs(now));
            self.then(|core| core.run_job(now));
            self.then(|core| core.run_watches(now));
        }
        // docs/spec/runtime/kernel.yaml, Freed; docs/spec/files/upload.yaml, Answer
        self.then(|core| {
            if core.calls.quiet()
                && (core.hosted.quiet() || core.carrying())
                && !core.handlers.as_ref().is_some_and(Handlers::running)
                && matches!(&core.client, ClientState::Idle(operations) if !operations.posting())
            {
                core.fence();
            }
        });
        let mut step = IDLE;
        self.then(|core| step = core.step(now));
        step
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/files/upload.yaml, Answer
    pub(super) fn fence(&mut self) {
        if let Phase::Halted(stop) = self.phase {
            self.moves(Phased::Drained);
            if matches!(stop, Stop::Close { .. }) {
                self.outbox.end_replays(&failed(&indeterminate().into()));
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/peers.yaml, Keyrings
    fn linked_keys(&mut self, now: Time) {
        match self.peers.keyrings(&mut self.sealing, &mut self.outbox) {
            Ok((linked, moved)) => {
                self.rendered(now, moved);
                if linked {
                    self.unseal();
                }
            }
            Err(error) => {
                self.broken.unread(error);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed, Served
    fn unseal(&mut self) {
        self.outbox.unsealed();
        self.calls.landed();
        if self.outbox.sealer.file_waited() {
            let rereads = self.watches.reread(None, &mut self.outbox);
            self.tally.reread(rereads);
        }
    }

    pub(super) fn stand_keys(&mut self) {
        let seed = self.slot.seed(&self.store);
        let loaded = self
            .outbox
            .sealer
            .stand(&self.store, seed, self.calls.changes());
        if loaded || self.reach_keys() {
            self.outbox.unsealed();
            self.calls.landed();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    fn reach_keys(&mut self) -> bool {
        let keying = self.slot.answering(&self.store);
        let online = matches!(self.client, ClientState::Active(_));
        let identified = online && self.replication.attached();
        let ended = (self.outbox.sealer.keying && !keying)
            || (self.outbox.sealer.online && !online)
            || (!self.outbox.sealer.identified && identified);
        self.outbox.sealer.reached(online, keying, identified);
        ended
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
            Some(sealer::Wanted::Renew(root)) => self.slot.renew(&root, &mut self.outbox),
            Some(sealer::Wanted::Leave) => self.slot.leave(&mut self.outbox),
            None => {}
        }
        let mut shares = sealer::Shares::default();
        if let Err(error) = self.outbox.sealer.present(&mut shares) {
            self.broken.unread(error);
        }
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
        rooting || self.watches.owing() || self.calls.owed()
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Owes
    #[inline(never)]
    fn turn_peers(&mut self, now: Time) -> bool {
        let mut busy = false;
        self.slot.stand(&self.store, &mut self.outbox);
        self.outbox.marker(self.slot.marker(&self.store));
        // docs/spec/runtime/kernel.yaml, Turn
        if self.reach_keys() {
            self.outbox.unsealed();
            self.calls.landed();
        }
        if self.recovery() {
            busy = true;
        }
        let online = matches!(&self.client, ClientState::Active(client) if client.connected());
        let turned = self.peers.turn(
            &self.store,
            &self.slot,
            self.replication.runtime(),
            (&mut self.outbox, online),
        );
        // docs/spec/runtime/kernel.yaml, Broken
        let turned = match turned {
            Ok(listed) => self
                .peers
                .drain(&self.store, &mut self.outbox)
                .map(|moved| (listed, moved)),
            Err(error) => {
                self.broken.unread(error);
                Ok((false, Moved::default()))
            }
        };
        if let Err(error) = self
            .reports
            .turn(&self.store, &mut self.peers, &mut self.outbox)
        {
            self.broken.unread(error);
        }
        let turned = turned.map(|(listed, moved)| (listed, self.rendered(now, moved)));
        match turned {
            // docs/spec/runtime/kernel.yaml, Owes
            Ok((true, _)) if matches!(self.client, ClientState::Active(_)) => busy = true,
            Ok((_, rendered)) if rendered || self.outbox.sealer.keyed() => {
                busy = true;
            }
            Ok(_) => {}
            Err(error) => {
                self.broken.unread(error);
            }
        }
        busy
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Slotted
    #[inline(never)]
    pub(super) fn reply(&mut self, now: Time, mut step: Step) -> Vec<u8> {
        self.spare();
        // docs/spec/runtime/kernel.yaml, Broken
        if let Err(error) = self.outbox.flush(&self.store) {
            self.broken.unread(error);
        }
        self.release_firsts();
        self.coordinate();
        self.then(|core| {
            if core.phase == Phase::Open && core.turn_peers(now) {
                step = Step::Busy;
            }
        });
        // docs/spec/runtime/kernel.yaml, Broken, Owes
        if let ClientState::Active(client) = &mut self.client
            && let Some(error) = client.unread()
        {
            self.broken.unread(error);
        }
        if let Some(unread) = self.broken.turned() {
            self.outbox.effect(&CoreEffect::Trace {
                span: "store.read".to_owned(),
                failure: unread,
            });
            step = Step::Busy;
        }
        // docs/spec/storage/end.md, Unknown
        if self.broke() {
            self.refuse_calls();
        }
        self.peers.answer(&mut self.outbox);
        // docs/spec/runtime/kernel.yaml, Broken, Owes
        if let Err(error) = self.outbox.flush(&self.store) {
            self.broken.unread(error);
            step = Step::Busy;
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
        if self.phase == Phase::Fenced(Stop::Reopen { emptied: true })
            && let Err(error) = self.anchor()
        {
            self.broken.unread(error);
            return Step::Busy;
        }
        // docs/spec/runtime/kernel.yaml, Owes
        let unwritten = self.watches.owing() && !self.ending()
            || self.phase == Phase::Open && self.reconciling()
            || self.calls.owed()
            || self.hosted.owes(self.calls.changes()) && (self.is_open() || !self.carrying())
            || matches!(&self.client, ClientState::Active(client) if client.owed() || !client.ended()
                && self.watches.unwritten())
            || self.startable(now)
            || self.pulling();
        match self.advance(now) {
            Ok(Step::Idle { .. }) if unwritten => Step::Busy,
            Ok(Step::Idle { .. }) if self.phase == Phase::Open => match self.wake(now) {
                Ok(wake) => Step::Idle { wake },
                Err(error) => {
                    self.broken.unread(error);
                    IDLE
                }
            },
            // docs/spec/runtime/kernel.yaml, Owes
            Ok(Step::Idle { .. }) if matches!(self.phase, Phase::Halted(_)) => Step::Idle {
                wake: self
                    .handlers
                    .as_ref()
                    .and_then(Handlers::wake)
                    .map(|at| scheduled(now, at)),
            },
            Ok(step) => step,
            Err(error) => {
                self.broken.fail(error.into());
                Step::Busy
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven; docs/spec/sync/contracts.yaml, Derived
    #[must_use]
    pub const fn unread() -> &'static str {
        "the replication driver ended"
    }
}
