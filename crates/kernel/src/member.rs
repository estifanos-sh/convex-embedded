//! docs/spec/runtime/kernel.yaml, Fenced

use crate::calls::CallId;
use crate::journal::Asker;
use crate::outbox::{Ended, On};
use crate::quoted::Recorded;
use crate::receipts::Receipt;
use crate::scope::{Attachment, Claim};
use binding::{CoreAnswer, CoreInput, Failure};
use value::{Time, Value};

use super::{Core, Phase, Phased, Stored, done, failed, provider_of, scope, signed};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Admitted, Released
    #[inline(never)]
    pub(super) fn arrive(&mut self, call: u32, hosted: bool) {
        let provider = self.number(hosted);
        self.outbox.stored(call, CoreAnswer::Provider { provider });
    }

    pub(super) fn number(&mut self, hosted: bool) -> u32 {
        let provider = self.judged(|identity, stage| identity.arrive(hosted, stage));
        self.journal.arrived(provider, hosted);
        provider
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/runtime/tabs.yaml, Judge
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
                landed,
                carried,
            } => {
                if matches!(self.phase, Phase::Closed(_)) {
                    self.refuse(CallId::Made(call));
                    return;
                }
                if let Some(failure) = scope::foreign(&client, &carried)
                    .or_else(|| self.scope.superseded(&client, generation))
                {
                    return self.outbox.settle(
                        (&self.store, &mut self.broken),
                        CallId::Made(call),
                        failed(&failure),
                    );
                }
                let provider = self.number(hosted);
                self.outbox.acks.attached(
                    provider,
                    carries.then_some(&client),
                    landed.and_then(|landed| u64::try_from(landed).ok()),
                );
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
                    (&self.store, &mut self.broken),
                    CallId::Made(call),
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
                self.receipts(Receipt::Ack {
                    client,
                    mutations: mutation_ids,
                });
            }
            CoreInput::Keep {
                client,
                mutation_ids,
            } => {
                self.receipts(Receipt::Keep {
                    client,
                    mutations: mutation_ids,
                });
            }
            CoreInput::Gone { worker } => {
                if let Some(provider) = self.scope.gone(&worker) {
                    self.depart(provider);
                    self.leave(provider);
                }
            }
            CoreInput::Ended { client } => {
                self.outbox.acks.ended(&client);
                if self.scope.ended(&client) {
                    self.receipts(Receipt::Clear { client });
                }
            }
            CoreInput::Applied { provider, landed } => {
                self.outbox
                    .acks
                    .applied(provider, u64::try_from(landed).unwrap_or(0));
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

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(super) fn receipts(&mut self, receipt: Receipt) {
        self.receipts.owe(receipt);
        self.write_receipts();
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
    pub(super) fn write_receipts(&mut self) {
        if !self.receipts.owed() || self.copying() {
            return;
        }
        self.receipts.write(&self.store, &mut self.broken);
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/mutations/revisions.yaml, Called
    pub(super) fn rows_kept(&mut self, kept: Vec<storage::RowKey>) {
        let kept: Vec<(String, String)> = kept
            .into_iter()
            .map(|row| (row.table, row.document_id))
            .collect();
        self.watches
            .placed(&kept, &mut self.outbox, &mut self.broken);
    }

    /// docs/spec/storage/outbox.md, Forwarded; docs/spec/mutations/revisions.yaml, Called
    fn row_answered(
        &mut self,
        durable: &str,
        refused: Option<(&str, Option<(&str, &Value)>)>,
    ) -> bool {
        let signed_out = self.identity.signed_out().to_owned();
        let held = std::sync::Arc::clone(self.calls.held());
        let kept = self.stored(&mut |step| {
            step.outbox()
                .forwarded(durable, refused, (&held, &signed_out))
        });
        match kept {
            Ok(kept) => {
                self.outbox.ungive(durable);
                self.rows_kept(kept);
                true
            }
            Err(error) => {
                self.outbox.effect(&binding::CoreEffect::Trace {
                    span: "store.forwarded".to_owned(),
                    failure: Failure::from(error),
                });
                false
            }
        }
    }

    pub(super) fn coordinate(&mut self) {
        for ended in self.outbox.ended() {
            let call = match ended {
                Ended::Called(call) => {
                    self.unbar(&[call]);
                    call
                }
                // docs/spec/storage/outbox.md, Late
                Ended::Heard(call) => call,
                // docs/spec/storage/outbox.md, Late
                Ended::Answered { call, durable } => {
                    if let Some(durable) = durable
                        && (self.phase != Phase::Open || !self.row_answered(&durable, None))
                    {
                        self.outbox.unsettled(Ended::Answered {
                            call,
                            durable: Some(durable),
                        });
                        continue;
                    }
                    self.unbar(&[call]);
                    continue;
                }
                // docs/spec/mutations/online.yaml, Offline
                Ended::Forwarded {
                    call,
                    durable,
                    told,
                    reopened,
                } => {
                    // docs/spec/mutations/revisions.yaml, Called
                    let refused = told
                        .recorded()
                        .filter(|_| self.outbox.unheard(call, reopened))
                        .map(Recorded::kept);
                    // docs/spec/runtime/tabs.yaml, Receipt
                    let error = told
                        .recorded()
                        .map(|recorded| crate::handlers::record(&recorded.clone().failure()));
                    if self.phase == Phase::Open
                        && !self.row_answered(
                            &durable,
                            error.as_deref().map(|error| {
                                let kept = refused.as_ref();
                                (error, kept.map(|(code, failure)| (*code, failure)))
                            }),
                        )
                    {
                        self.outbox.unsettled(Ended::Forwarded {
                            call,
                            durable,
                            told,
                            reopened,
                        });
                        continue;
                    }
                    self.outbox.forwarded(call, told, reopened);
                    self.unbar(&[call]);
                    call
                }
            };
            if let Some(client) = self.scope.settled(call) {
                self.receipts(Receipt::Clear { client });
            }
        }
        for (call, request) in self.outbox.unjoined() {
            self.called(call, request);
        }
        self.floored();
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(super) fn floored(&mut self) {
        let names = self.outbox.acks.moved();
        if !names.is_empty() {
            self.receipts(Receipt::Named { names });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    #[inline(never)]
    pub(super) fn leave(&mut self, provider: u32) {
        self.journal.retired(provider);
        if self.identity.retire(
            provider,
            &mut self.calls,
            (&self.store, &mut self.broken),
            &mut self.outbox,
        ) {
            self.idle();
        }
        self.judged(|_, _| ());
        self.renamed();
        self.outbox
            .depart((&self.store, &mut self.broken), provider);
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/auth/claims.yaml, Shown
    pub(super) fn show(&mut self, provider: u32, visible: bool) {
        if let Some(stamped) = self.identity.show(provider, visible) {
            self.journal.shown(provider, visible, stamped);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(super) fn set_source(
        &mut self,
        provider: u32,
        source: bool,
        fresh: bool,
        generation: Option<u32>,
    ) {
        let first = self.identity.made_as(provider) == 0;
        if let Some(generation) =
            self.judged(|identity, stage| identity.set(provider, source, fresh, generation, stage))
        {
            self.journal.set(provider, source, fresh, generation);
            // docs/spec/runtime/kernel.yaml, Subscribed
            if first {
                for (subscriber, stand) in self.outbox.fan.sourced(provider) {
                    if let Some(input) = self.outbox.fan.remade(subscriber, stand) {
                        self.watch(CoreInput::Unwatch { watch: subscriber });
                        self.watch(input);
                    }
                }
            }
        }
        self.renamed();
    }

    #[inline(never)]
    pub(super) fn called(&mut self, call: u32, mut request: binding::CallRequest) {
        if let Some(mut trace) = self.outbox.traced() {
            trace.call(CallId::Made(call), &request);
        }
        self.coordinate();
        if let Some(landed) = request.landed.and_then(|landed| u64::try_from(landed).ok()) {
            self.outbox.acks.named(CallId::Made(call), landed, false);
            if let Some(client) = provider_of(&request.stand) {
                self.outbox.acks.applied(client, landed);
            }
            self.floored();
        }
        self.outbox.call(CallId::Made(call), &request.stand);
        let replay = request.replay.take();
        match self.scope.receipt(CallId::Made(call), replay.clone()) {
            Claim::Bare => {}
            Claim::Keeps(kept) => {
                request.replay = Some(kept);
                self.outbox.track(CallId::Made(call));
            }
            Claim::Joins(original) => {
                request.replay = replay.map(|replay| binding::Replay {
                    carried: true,
                    ..replay
                });
                return self.outbox.join(original, call, request);
            }
        }
        self.calls.owe(call, request.kind);
        self.order(CoreInput::Call { call, request });
    }

    pub(super) fn take(&mut self, now: Time, input: CoreInput) {
        self.journal.note(&input);
        match input {
            CoreInput::Start { call, options } => self.start(Asker::Host(call), options),
            CoreInput::Stop { call } => self.stop(call),
            CoreInput::Flush { call }
            | CoreInput::Reset { call }
            | CoreInput::Fence { call, .. }
                if matches!(self.phase, Phase::Closed(_)) =>
            {
                self.refuse(CallId::Made(call));
            }
            CoreInput::Close { call } if matches!(self.phase, Phase::Closed(_)) => {
                let answer = self.store.close_step().map(|_| ()).map_err(Failure::from);
                self.settle(CallId::Made(call), done(answer));
            }
            CoreInput::Arrive { call, hosted } => self.arrive(call, hosted),
            input @ (CoreInput::Attach { .. }
            | CoreInput::Ack { .. }
            | CoreInput::Keep { .. }
            | CoreInput::Gone { .. }
            | CoreInput::Ended { .. }
            | CoreInput::Applied { .. }
            | CoreInput::Heard { .. }) => self.coordinated(input),
            CoreInput::Auth {
                call,
                provider,
                source,
                fresh,
            } => {
                self.set_source(provider, source, fresh, None);
                self.settle(CallId::Made(call), CoreAnswer::Done);
            }
            CoreInput::Retire { provider } => self.leave(provider),
            CoreInput::Visibility { provider, visible } => {
                self.show(provider, visible);
                if !visible {
                    self.hidden();
                }
            }
            CoreInput::Pressed => self.pressed(),
            input @ CoreInput::Token { .. } => self.token(input),
            CoreInput::Call { call, request } => self.called(call, request),
            input @ CoreInput::Abandon { .. } => self.order(input),
            input @ CoreInput::Install { .. } => self.install_input(now, input),
            #[cfg(unix)]
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } if self.install.served_mut().and_then(|served| served.op()) == Some(op) => {
                self.pack_fetched(now, op, status, failure.as_ref());
            }
            input @ CoreInput::Jobs { .. } => {
                self.schedule.take(&input);
                let (_, _, link) = self.ladder();
                self.relink(link);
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
                    (&self.store, &mut self.broken),
                    CallId::Made(call),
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
            CoreInput::Close { call } => {
                self.closes();
                self.asked.closes.push(call);
            }
            input => self.give(input),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[inline(never)]
    pub(super) fn closes(&mut self) {
        #[cfg(unix)]
        self.pack_close();
        self.setup_close();
        let open = self.phase == Phase::Open;
        self.notice();
        self.moves(Phased::Close);
        self.receipts(Receipt::Flush);
        self.hosted.stir();
        if open && !self.ending() {
            self.end_firsts();
            self.close_client();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(super) fn end_firsts(&mut self) {
        if !self.carrying() {
            let refused = failed(&self.refused().into());
            for watch in self
                .outbox
                .end_firsts((&self.store, &mut self.broken), &refused)
            {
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
                Some(request) => self.carry_call(call, request, None),
                None => self.refuse(call),
            }
            self.watch(CoreInput::Unwatch { watch });
        }
    }
}
