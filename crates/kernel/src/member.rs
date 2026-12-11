//! Tabs arriving at and leaving the core, and their coordination.

use crate::outbox::On;
use crate::scope::{Attachment, Claim};
use binding::{CoreAnswer, CoreInput, Failure};
use storage::{EmbeddedStore, StorageError};
use value::Time;

#[cfg(unix)]
use super::served;
use super::{Core, Phase, Stop, Stored, done, failed, provider_of, scope, signed, stage};

impl Core {
    /// A client of the store arrived: the core numbers its provider, which its calls and watches
    /// are made as.
    #[inline(never)]
    pub(super) fn arrive(&mut self, call: u32, hosted: bool) {
        let provider = self.number(hosted);
        self.outbox.settle(call, CoreAnswer::Provider { provider });
    }

    pub(super) fn number(&mut self, hosted: bool) -> u32 {
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        let provider = self.identity.arrive(hosted, &mut stage);
        self.journal.arrived(provider, hosted);
        provider
    }

    /// An input of the scope's workers (docs/spec/runtime/tabs.yaml, Judge): a worker attached to this
    /// term, so its client arrives and each request it carried is judged; a client acknowledged
    /// answers or ended; a worker ended; a term was heard.
    #[inline(never)]
    pub(super) fn coordinated(&mut self, input: CoreInput) {
        match input {
            CoreInput::Attach {
                call,
                worker,
                client,
                generation,
                hosted,
                carries,
                held,
                reset,
                carried,
            } => {
                if matches!(self.phase, Phase::Closed(_)) {
                    self.outbox
                        .settle(call, failed(&Failure::from(self.refused())));
                    return;
                }
                if let Some(failure) = scope::foreign(&client, &carried)
                    .or_else(|| self.scope.superseded(&client, generation))
                {
                    return self.outbox.settle(call, failed(&failure));
                }
                let provider = self.number(hosted);
                let judged = self.scope.attach(&Attachment {
                    worker: &worker,
                    client: &client,
                    generation,
                    provider,
                    carries,
                    held,
                    reset,
                    carried: &carried,
                });
                if judged.attend {
                    self.outbox.effect(&binding::CoreEffect::Attend { client });
                }
                self.outbox.settle(
                    call,
                    CoreAnswer::Attached {
                        provider,
                        fates: judged.fates,
                    },
                );
            }
            CoreInput::Ack {
                client,
                mutation_ids,
            } => {
                self.receipts(&mut |store| store.mutation().receipt().ack(&client, &mutation_ids));
            }
            CoreInput::Keep {
                client,
                mutation_ids,
            } => {
                self.receipts(&mut |store| store.mutation().receipt().keep(&client, &mutation_ids));
            }
            CoreInput::Gone { worker } => {
                if let Some(provider) = self.scope.gone(&worker) {
                    self.depart(provider);
                    self.leave(provider);
                }
            }
            CoreInput::Ended { client } => {
                if self.scope.ended(&client) {
                    self.receipts(&mut |store| store.mutation().receipt().clear(&client));
                }
            }
            CoreInput::Heard { fence, leader } => {
                if let Some(failure) = self.scope.heard(&fence, &leader) {
                    self.outbox
                        .effect(&binding::CoreEffect::Deposed { failure });
                }
            }
            _ => {}
        }
    }

    /// Writes the receipts as `work` does; a failure is the turn's.
    pub(super) fn receipts(
        &mut self,
        work: &mut dyn FnMut(&EmbeddedStore) -> Result<(), StorageError>,
    ) {
        if let Err(error) = self.stored(work) {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    pub(super) fn coordinate(&mut self) {
        for call in self.outbox.ended() {
            self.unbar(&[call]);
            if let Some(client) = self.scope.settled(call) {
                self.receipts(&mut |store| store.mutation().receipt().clear(&client));
            }
        }
        for (call, request) in self.outbox.unjoined() {
            self.called(call, request);
        }
    }

    /// `client` acknowledged the landing `landed`, or left with none: the held fields' floor
    /// follows the least live acknowledgement (build5.md §9.2).
    pub(super) fn acked(&mut self, client: u32, landed: Option<u64>) {
        let floor = self.acks.floor();
        match landed {
            Some(landed) => {
                self.acks.ack(client, landed);
            }
            None => self.acks.leave(client),
        }
        let moved = self.acks.floor();
        if moved != floor {
            self.receipts(&mut |store| store.fields().floor(moved));
        }
    }

    /// The client of `provider` left: what waited on it is left, and with no client that
    /// replicates left, replication stops.
    #[inline(never)]
    pub(super) fn leave(&mut self, provider: u32) {
        self.journal.retired(provider);
        self.acked(provider, None);
        if self
            .identity
            .retire(provider, &mut self.calls, &mut self.outbox)
        {
            self.idle();
        }
        self.outbox.depart(provider);
    }

    /// The page of `provider` was shown or hidden (docs/spec/sync/auth/claims.yaml, Shown).
    pub(super) fn show(&mut self, provider: u32, visible: bool) {
        if let Some(stamped) = self.identity.show(provider, visible) {
            self.journal.shown(provider, visible, stamped);
        }
    }

    /// The application set the token source of `provider`, the `generation`th when a reopen sets
    /// it again.
    pub(super) fn set_source(
        &mut self,
        provider: u32,
        source: bool,
        fresh: bool,
        generation: Option<u32>,
    ) {
        let first = self.identity.made_as(provider) == 0;
        let mut stage = stage(
            &self.store,
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        if let Some(generation) = self
            .identity
            .set(provider, source, fresh, generation, &mut stage)
        {
            self.journal.set(provider, source, fresh, generation);
            // The subscribers made as the store's own identity before this first source are
            // made again as the provider, reading loading until its identity is admitted.
            if first {
                for (subscriber, input) in self.outbox.fan.sourced(provider) {
                    self.watch(CoreInput::Unwatch { watch: subscriber });
                    self.watch(input);
                }
            }
        }
    }

    #[inline(never)]
    pub(super) fn called(&mut self, call: u32, mut request: binding::CallRequest) {
        if let Some(mut trace) = self.outbox.traced() {
            trace.call(call, &request);
        }
        self.coordinate();
        if let (Some(client), Some(landed)) = (provider_of(&request.stand), request.landed) {
            self.acked(client, Some(u64::try_from(landed).unwrap_or(0)));
        }
        self.outbox.call(call, &request.stand);
        let replay = request.replay.take();
        match self.scope.receipt(call, replay.clone()) {
            Claim::Bare => {}
            Claim::Keeps(kept) => {
                request.replay = Some(kept);
                self.outbox.track(call);
            }
            Claim::Joins(original) => {
                request.replay = replay.map(|replay| binding::Replay {
                    carried: true,
                    ..replay
                });
                return self.outbox.join(original, call, request);
            }
        }
        self.order(CoreInput::Call { call, request });
    }

    pub(super) fn take(&mut self, now: Time, input: CoreInput) {
        self.journal.note(&input);
        match input {
            CoreInput::Start { call, options } => self.start(call, options),
            CoreInput::Stop { call } => self.stop(call),
            CoreInput::Flush { call }
            | CoreInput::Reset { call }
            | CoreInput::Fence { call, .. }
                if matches!(self.phase, Phase::Closed(_)) =>
            {
                self.outbox
                    .settle(call, failed(&Failure::from(self.refused())));
            }
            CoreInput::Close { call } if matches!(self.phase, Phase::Closed(_)) => {
                let answer = self.store.close_step().map(|_| ()).map_err(Failure::from);
                self.outbox.settle(call, done(answer));
            }
            CoreInput::Arrive { call, hosted } => self.arrive(call, hosted),
            input @ (CoreInput::Attach { .. }
            | CoreInput::Ack { .. }
            | CoreInput::Keep { .. }
            | CoreInput::Gone { .. }
            | CoreInput::Ended { .. }
            | CoreInput::Heard { .. }) => self.coordinated(input),
            CoreInput::Auth {
                call,
                provider,
                source,
                fresh,
            } => {
                self.set_source(provider, source, fresh, None);
                self.outbox.settle(call, CoreAnswer::Done);
            }
            CoreInput::Retire { provider } => self.leave(provider),
            CoreInput::Visibility { provider, visible } => self.show(provider, visible),
            input @ CoreInput::Token { .. } => self.token(input),
            CoreInput::Call { call, request } => self.called(call, request),
            input @ CoreInput::Abandon { .. } => self.order(input),
            input @ CoreInput::Install { .. } => self.install_input(now, input),
            #[cfg(unix)]
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } if self.served.as_ref().and_then(served::Served::op) == Some(op) => {
                self.pack_fetched(now, op, status, failure.as_ref());
            }
            input @ CoreInput::Jobs { local } => {
                let reached = self.reaches();
                self.watches.replicates(local);
                if reached != self.reaches() {
                    self.calls.landed();
                    self.hosted.settled();
                }
                self.schedule.take(&input);
            }
            CoreInput::Fetched { op, reply, failure } => self.fetched(now, op, reply, failure),
            input @ (CoreInput::Stage { .. }
            | CoreInput::Write { .. }
            | CoreInput::Open { .. }
            | CoreInput::Release { .. }) => self.files(now, input),
            input @ (CoreInput::Watch { .. } | CoreInput::Unwatch { .. }) => self.watch(input),
            CoreInput::Unheld { watch } => self.outbox.joined(watch),
            CoreInput::Shown { watch, owed } => {
                self.outbox.fan.told(watch, Some(owed));
                self.outbox.leases();
            }
            CoreInput::Commit { call, change } => {
                self.replication.owe();
                let at = self.watches.commit(&change, &mut self.outbox);
                self.outbox.settle_at(
                    call,
                    CoreAnswer::Committed { at: signed(at) },
                    at,
                    On::Device(None),
                );
            }
            CoreInput::Flush { call } => self.asked.flushes.push(call),
            CoreInput::Fence {
                call,
                floor,
                leader,
            } => {
                self.asked.stored.push_back(Stored::Fence {
                    call,
                    floor,
                    leader,
                });
            }
            CoreInput::Reset { call } => self.asked.stored.push_back(Stored::Reset { call }),
            CoreInput::Close { call } => self.closes(call),
            input => self.give(input),
        }
    }

    /// The host's close: the store stops once what it holds is answered.
    #[inline(never)]
    fn closes(&mut self, call: u32) {
        #[cfg(unix)]
        self.pack_close();
        self.setup_close();
        let open = self.phase == Phase::Open;
        self.phase = match self.phase {
            Phase::Open => Phase::Halted(Stop::Close { ended: false }),
            Phase::Halted(stop) => Phase::Halted(stop.closed()),
            Phase::Fenced(stop) => Phase::Fenced(stop.closed()),
            Phase::Closed(stop) => Phase::Closed(stop),
        };
        self.asked.closes.push(call);
        self.receipts(&mut |store| store.mutation().receipt().flush());
        self.hosted.stir();
        if open {
            self.end_firsts();
            self.close_client();
        }
    }

    /// Refuses every query call a watch of the core's own still answers: the store stops. One the
    /// reopen carries is asked again of the reopened instance.
    pub(super) fn end_firsts(&mut self) {
        if !self.carrying() {
            for watch in self.outbox.end_firsts(&failed(&self.refused().into())) {
                self.watch(CoreInput::Unwatch { watch });
            }
            return;
        }
        for (watch, call) in self.outbox.carry_firsts() {
            match self
                .watches
                .request(watch)
                .or_else(|| self.hosted.request(watch))
            {
                Some(request) => self.carried.push(CoreInput::Call { call, request }),
                None => self.outbox.settle(call, failed(&self.refused().into())),
            }
            self.watch(CoreInput::Unwatch { watch });
        }
    }
}
