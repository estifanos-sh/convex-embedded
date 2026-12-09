//! One run of the core's loop, and its reply.

use crate::client::Arrived;
use crate::handlers::Handlers;
use binding::{CoreEffect, CoreInput, Reply};
use value::Time;

use super::{
    ClientState, Core, IDLE, Phase, Step, Stop, dispatch, failed, indeterminate, scheduled, sealer,
};

impl Core {
    /// `exchange` for inputs the host already holds decoded. Each stage of the turn is its own
    /// function, compiled apart (docs/engineering/size.yaml, Compiles).
    pub fn run(&mut self, now: Time, decoded: Vec<CoreInput<'_>>) -> Vec<u8> {
        let _turn = value::region::Turn::begin();
        self.slot.sealed = false;
        self.store.clock().write(now);
        self.outbox.spans.at(now);
        let mut frames = Vec::new();
        for input in decoded {
            self.input(now, input, &mut frames);
        }
        self.prepare(now);
        let step = if self.store.gate().held() || matches!(self.phase, Phase::Closed(_)) {
            self.keep(frames);
            IDLE
        } else {
            self.supervise(now);
            self.send_hosted(now);
            if matches!(self.client, ClientState::Active(_)) {
                self.online(now, frames);
            } else {
                self.offline(now, frames);
            }
            self.conclude(now)
        };
        // The turn that notices the end owes the next, which stops the instance.
        let step = if self.notice() { Step::Busy } else { step };
        self.reply(step)
    }

    /// The turn's work before the client's: what the inputs placed, admitted, held and served.
    #[inline(never)]
    fn prepare(&mut self, now: Time) {
        let online = matches!(&self.client, ClientState::Active(client) if client.connected());
        self.placed(online);
        if let Err(error) = self.admit() {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.stand_keys();
        self.hold();
        self.serve_calls(now);
        self.run_watches(now);
        self.wake_actions(now);
        self.stand_keys();
        if let Err(error) = self.outbox.sealer.keep() {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.linked_keys();
    }

    /// The rows the session placed and the rooms rendered, which the watches reading them run
    /// again over.
    fn placed(&mut self, online: bool) {
        match self.peers.placed(&self.store, online, &mut self.outbox) {
            Ok(placed) => self.watches.placed(&placed, &mut self.outbox),
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    /// The turn with no client: the peers' lane, and the operations it holds settled.
    #[inline(never)]
    fn offline(&mut self, now: Time, frames: Vec<Arrived<'_>>) {
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        if let Err(error) = self.peers.lane(&self.store, false, &mut self.outbox) {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.peers.dropped(&mut self.outbox);
        if let Err(error) = Self::settle(&self.store, now, operations, &mut self.posted) {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.keep(frames);
    }

    /// The client's run, with what the peers and the keys hand it and take from it.
    #[inline(never)]
    fn online(&mut self, now: Time, frames: Vec<Arrived<'_>>) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, None);
        self.watches.write(&lens, client);
        client.list(now, self.peers.listing());
        client.home(now, self.peers.rooms.asks());
        if let Err(error) = self.peers.offer(&self.store, &mut self.outbox) {
            self.failure.get_or_insert_with(|| error.into());
        }
        let shared = match self
            .peers
            .below(&self.store)
            .and_then(|below| Ok((below, self.peers.asked(&self.store)?)))
            .and_then(|(below, asked)| {
                let withheld = self.outbox.sealer.withheld(&self.store)?;
                Ok((below, withheld, asked))
            }) {
            Ok((below, withheld, asked)) => {
                client.share(now, below.into_iter().chain(withheld).min(), asked);
                Some((below, withheld, asked))
            }
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
                None
            }
        };
        client.resolve(now, self.peers.resolving(&mut self.outbox));
        client.placed(now, self.peers.pending(&mut self.outbox));
        match self.store.fields().wanting() {
            Ok(true) => client.wanted(now),
            Ok(false) => {}
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
        let (reads, appends, reloaded) = self.outbox.sealer.wanted();
        client.keyrings(now, reads, appends, reloaded);
        client.run(now, &mut self.outbox, &mut self.watches, frames);
        self.peers.moved(client.listed());
        if let Err(error) = self
            .peers
            .lane(&self.store, client.connected(), &mut self.outbox)
        {
            self.failure.get_or_insert_with(|| error.into());
        }
        match self
            .peers
            .placed(&self.store, client.connected(), &mut self.outbox)
        {
            Ok(placed) => self.watches.placed(&placed, &mut self.outbox),
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
        // docs/spec/sync/keys.yaml, Held: what the driver answered, taken in the turn it
        // landed; what that lets this device sign leaves in the turn this one owes.
        let answers = client.keyring_answers();
        let turned = self.outbox.sealer.turn(&mut self.sealing, answers);
        // docs/spec/sync/keys.yaml, Ordered: an answer this turn took may end the sealer's hold on
        // the pushes, which no later event would otherwise lift.
        if let Some((below, withheld, asked)) = shared {
            match self.outbox.sealer.withheld(&self.store) {
                Ok(now_withheld) if now_withheld != withheld => {
                    client.share(now, below.into_iter().chain(now_withheld).min(), asked);
                }
                Ok(_) => {}
                Err(error) => {
                    self.failure.get_or_insert_with(|| error.into());
                }
            }
        }
        let linked = turned.and_then(|turned| {
            let linked = self.peers.keyrings(&mut self.sealing, &mut self.outbox)?;
            Ok(turned || linked)
        });
        match linked {
            Ok(true) => {
                self.outbox.unsealed();
                self.calls.landed();
                // docs/spec/fields/sealed.yaml, Served: a sealed file's URL waited on a key,
                // which no commit lands, so the answer runs the watches again.
                if self.outbox.sealer.file_waited() {
                    let rereads = self.watches.reread(None, &mut self.outbox);
                    self.tally.reread(rereads);
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
        let lens = dispatch::lens(self.handlers.as_ref(), &self.calls, Some(&*client));
        self.watches.took(&lens, &mut self.outbox);
        self.watches.report(&mut self.outbox);
        if let Err(error) = self.peers.carry(
            now,
            &self.store,
            client,
            &mut self.outbox,
            &mut self.watches,
        ) {
            self.failure.get_or_insert_with(|| error.into());
        }
        let report = client.report();
        self.reported(report);
    }

    /// The turn's work after the client's, and the step it owes.
    #[inline(never)]
    fn conclude(&mut self, now: Time) -> Step {
        if let Err(error) = self.admit() {
            self.failure.get_or_insert_with(|| error.into());
        }
        self.settled_turn();
        self.serve();
        if self.phase == Phase::Open {
            self.expire_jobs(now);
            self.run_job(now);
            self.run_watches(now);
        }
        // The store closes only once every POST the client left has kept its receipt: the
        // answer is the event that ends the wait (docs/spec/files/upload.yaml, Answer).
        if let Phase::Halted(stop) = self.phase
            && self.calls.quiet()
            && (self.hosted.quiet() || self.carrying())
            && !self.handlers.as_ref().is_some_and(Handlers::running)
            && matches!(&self.client, ClientState::Idle(operations) if !operations.posting())
        {
            self.phase = Phase::Fenced(stop);
            if matches!(stop, Stop::Close { .. }) {
                self.outbox.end_replays(&failed(&indeterminate().into()));
            }
        }
        self.step(now)
    }

    /// The sealed keys of the partition the store stands in, loaded once the device key's slot
    /// answered, and the deliveries held back for them delivered (docs/spec/fields/sealed.yaml,
    /// Unkeyed).
    /// docs/spec/sync/peers.yaml, Keyrings: the key records the session's links brought, taken as
    /// the deployment's answers are, and the tips its links told answered; a key that moved
    /// delivers again every call and answer that waited on one.
    fn linked_keys(&mut self) {
        match self.peers.keyrings(&mut self.sealing, &mut self.outbox) {
            Ok(true) => {
                self.outbox.unsealed();
                self.calls.landed();
                if self.outbox.sealer.file_waited() {
                    let rereads = self.watches.reread(None, &mut self.outbox);
                    self.tally.reread(rereads);
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
            }
        }
    }

    pub(super) fn stand_keys(&mut self) {
        let seed = self.slot.seed(&self.store);
        let loaded = self.outbox.sealer.stand(&self.store, seed);
        if loaded || self.reach_keys() {
            self.outbox.unsealed();
            self.calls.landed();
        }
    }

    /// Hands the keys what decides whether unloaded ones may still load: the session, the slot's
    /// answer and the session's identity answer. Answers whether one ended, the event that
    /// refuses what waited on a key instead of loading it.
    fn reach_keys(&mut self) -> bool {
        let keying = self.slot.answering(&self.store);
        let online = matches!(self.client, ClientState::Active(_));
        let identified = online && self.replication.attached();
        let ended =
            (self.outbox.sealer.keying && !keying) || (self.outbox.sealer.online && !online);
        self.outbox.sealer.reached(online, keying, identified);
        ended
    }

    /// What the recovery slot is asked this turn, asked, and what it holds handed to the keys; a
    /// move of what `_embedded/keys` reads runs its watches and its waiting calls again, and owes
    /// the next turn when it queued one, or when the code it handed is the one the account's root
    /// waited on, which the next turn's keyring advance signs whether or not anything reads the
    /// keys: a move with no work owes none, so no exchange comes back to find nothing
    /// (docs/spec/sync/keys.yaml, Recovery, Unlocked; docs/spec/storage/maintenance.md, Unit).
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
            self.failure.get_or_insert_with(|| error.into());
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

    /// The reply that ends a turn whose step is `step`: the effects the outbox released, the
    /// device key's slot asked or told last, and its owed `fill` after them.
    #[inline(never)]
    pub(super) fn reply(&mut self, mut step: Step) -> Vec<u8> {
        // docs/spec/storage/close.md, Steps
        let closing = !self.is_open() && self.failure == Some(self.refused().into());
        if self.ending() || closing {
            // The instance's end is what every failure it raised says; the reopen answers it.
            self.failure = None;
        }
        self.outbox.flush(&self.store);
        self.release_firsts();
        self.coordinate();
        if self.phase == Phase::Open {
            self.slot.stand(&self.store, &mut self.outbox);
            // The turn's session may have attached or ended, and its slot been asked, since the
            // keys last stood: what they answer reads that now, not at the next turn's input.
            if self.reach_keys() {
                self.outbox.unsealed();
                self.calls.landed();
            }
            if self.recovery() {
                step = Step::Busy;
            }
            let turned = self.peers.turn(
                &self.store,
                &self.slot,
                self.replication.runtime(),
                &mut self.outbox,
            );
            // docs/spec/sync/peers.yaml, Closed: the close dropped every foreign cell, which the
            // watches read again in the turn this one owes.
            if std::mem::take(&mut self.peers.closed) {
                let rereads = self.watches.reread(None, &mut self.outbox);
                self.tally.reread(rereads);
                step = Step::Busy;
            }
            if let Err(error) = self
                .reports
                .turn(&self.store, &mut self.peers, &mut self.outbox)
            {
                self.failure.get_or_insert_with(|| error.into());
            }
            match turned {
                // The driver takes a moved listing in the turn this one owes.
                Ok(true) if matches!(self.client, ClientState::Active(_)) => step = Step::Busy,
                Ok(_) if self.outbox.sealer.keyed() || self.peers.rooms.owes() => {
                    step = Step::Busy;
                }
                Ok(_) => {}
                Err(error) => {
                    self.failure.get_or_insert_with(|| error.into());
                }
            }
        }
        self.peers.answer(&mut self.outbox);
        self.outbox.flush(&self.store);
        #[cfg(feature = "counters")]
        let released = storage::Phase::enter("reply release");
        let effects = self.outbox.release();
        #[cfg(feature = "counters")]
        drop(released);
        #[cfg(feature = "counters")]
        let _encode = storage::Phase::enter("reply encode");
        if effects.is_empty()
            && let Some(error) = self.failure.take()
        {
            return Reply::failed(&error);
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

    /// Whether the reply of the last exchange holds a seed (a `fill`), which its host wipes once it
    /// read it (docs/spec/sync/keys.yaml, Slot).
    #[must_use]
    pub const fn sealed(&self) -> bool {
        self.slot.sealed
    }

    /// What the core owes after its turn: the watches' runs and scope writes, a unit of the
    /// store's maintenance or close, or the wake of its earliest scheduled job.
    #[inline(never)]
    pub(super) fn step(&mut self, now: Time) -> Step {
        // An ending instance runs no watch: its queue is the reopened instance's to run.
        let unwritten = self.watches.owing() && !self.ending()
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
                    self.failure.get_or_insert_with(|| error.into());
                    IDLE
                }
            },
            // A stop waits for the run in flight, so a sleeping action's wake is all it waits on.
            Ok(Step::Idle { .. }) if matches!(self.phase, Phase::Halted(_)) => Step::Idle {
                wake: self
                    .handlers
                    .as_ref()
                    .and_then(Handlers::wake)
                    .map(|at| scheduled(now, at)),
            },
            Ok(step) => step,
            Err(error) => {
                self.failure.get_or_insert_with(|| error.into());
                Step::Busy
            }
        }
    }

    /// Why a frame the core no longer reads was not taken: every host closes the socket with it.
    pub const UNREAD: &'static str = "the replication driver ended";
}
