//! docs/spec/runtime/kernel.yaml, Fenced

use crate::calls::CallId;
use crate::life::Life;
use crate::open::Open;
use crate::outbox::Ended;
use crate::quoted::Recorded;
use crate::tabs::{Attachment, Claim, Receipt, foreign};
use crate::turn::Turn;
use crate::{failed, provider_of};
use binding::Sourced;
use binding::{CoreAnswer, CoreInput, Failure};
use value::Value;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Admitted, Released
    #[inline(never)]
    pub(crate) fn arrive(&mut self, turn: &mut Turn<'_>, call: u32, hosted: bool) {
        let provider = self.number(turn, hosted);
        turn.out.stored(call, CoreAnswer::Provider { provider });
    }

    fn number(&mut self, turn: &mut Turn<'_>, hosted: bool) -> u32 {
        let provider = self.judged(turn, |identity, stage| identity.arrive(hosted, stage));
        self.journal.arrived(provider, hosted);
        provider
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/runtime/tabs.yaml, Judge
    #[inline(never)]
    pub(crate) fn attach(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        let CoreInput::Attach {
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
        } = input
        else {
            return;
        };
        if matches!(turn.life, Life::Closed { .. }) {
            self.refuse(turn, CallId::Made(call));
            return;
        }
        if let Some(failure) =
            foreign(&client, &carried).or_else(|| self.tabs.scope.superseded(&client, generation))
        {
            return self.settle(turn, CallId::Made(call), failed(&failure));
        }
        let provider = self.number(turn, hosted);
        turn.out.acks.attached(
            provider,
            carries.then_some(&client),
            landed.and_then(|landed| u64::try_from(landed).ok()),
        );
        let judged = self.tabs.scope.attach(&Attachment {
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
            turn.out.effect(&binding::CoreEffect::Attend { client });
        }
        self.settle(
            turn,
            CallId::Made(call),
            CoreAnswer::Attached {
                provider,
                fates: judged.fates,
            },
        );
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn receipts(&mut self, turn: &mut Turn<'_>, receipt: Receipt) {
        self.tabs.receipts.owe(receipt);
        self.write_receipts(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
    pub(crate) fn write_receipts(&mut self, turn: &mut Turn<'_>) {
        if !self.tabs.receipts.owed() || self.copying(turn.life) {
            return;
        }
        self.tabs
            .receipts
            .write(turn.store, &mut turn.budget.broken);
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn rows_kept(&mut self, kept: Vec<storage::RowKey>) {
        let kept: Vec<(String, String)> = kept
            .into_iter()
            .map(|row| (row.table, row.document_id))
            .collect();
        self.watches.placed(&kept);
    }

    /// docs/spec/storage/outbox.md, Forwarded; docs/spec/mutations/revisions.yaml, Called
    fn row_answered(
        &mut self,
        turn: &mut Turn<'_>,
        durable: &str,
        refused: Option<(&str, Option<(&str, &Value)>)>,
    ) -> bool {
        let signed_out = self.identity.signed_out().to_owned();
        let held = std::sync::Arc::clone(self.calls.held());
        let kept = turn.stored(&mut |step| {
            step.lifecycle()
                .outbox()
                .forwarded(durable, refused, (&held, &signed_out))
        });
        match kept {
            Ok(kept) => {
                turn.out.ungive(durable);
                self.rows_kept(kept);
                // docs/spec/mutations/online.yaml, Barrier
                self.hosted.unbarred();
                self.replication.owe();
                true
            }
            Err(error) => {
                turn.out.effect(&binding::CoreEffect::Trace {
                    span: "store.forwarded".to_owned(),
                    failure: Failure::from(error),
                });
                false
            }
        }
    }

    pub(crate) fn coordinate(&mut self, turn: &mut Turn<'_>) {
        for ended in turn.out.ended() {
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
                        && (!turn.life.is_open() || !self.row_answered(turn, &durable, None))
                    {
                        turn.out.unsettled(Ended::Answered {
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
                        .filter(|_| turn.out.unheard(call, reopened))
                        .map(Recorded::kept);
                    // docs/spec/runtime/tabs.yaml, Receipt
                    let error = told
                        .recorded()
                        .map(|recorded| crate::handlers::record(&recorded.clone().failure()));
                    if turn.life.is_open()
                        && !self.row_answered(
                            turn,
                            &durable,
                            error.as_deref().map(|error| {
                                let kept = refused.as_ref();
                                (error, kept.map(|(code, failure)| (*code, failure)))
                            }),
                        )
                    {
                        turn.out.unsettled(Ended::Forwarded {
                            call,
                            durable,
                            told,
                            reopened,
                        });
                        continue;
                    }
                    turn.out.forwarded(call, told, reopened);
                    self.unbar(&[call]);
                    call
                }
            };
            if let Some(client) = self.tabs.scope.settled(call) {
                self.receipts(turn, Receipt::Clear { client });
            }
        }
        for (call, request) in turn.out.unjoined() {
            self.called(turn, call, request);
        }
        self.floored(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) fn floored(&mut self, turn: &mut Turn<'_>) {
        let names = turn.out.acks.moved();
        if !names.is_empty() {
            self.receipts(turn, Receipt::Named { names });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    #[inline(never)]
    pub(crate) fn leave(&mut self, turn: &mut Turn<'_>, provider: u32) {
        self.journal.retired(provider);
        if self.identity.retire(
            provider,
            &mut self.calls,
            (turn.store, &mut turn.budget.broken),
            turn.out,
        ) {
            self.idle(turn);
        }
        self.judged(turn, |_, _| ());
        self.renamed(turn);
        turn.out.depart(
            (turn.store, &mut turn.budget.broken, &mut self.sealer),
            provider,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/sync/auth/claims.yaml, Shown
    pub(crate) fn show(&mut self, provider: u32, visible: bool) {
        if let Some(stamped) = self.identity.show(provider, visible) {
            self.journal.shown(provider, visible, stamped);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) fn set_source(
        &mut self,
        turn: &mut Turn<'_>,
        provider: u32,
        source: Sourced,
        fresh: bool,
        generation: Option<u32>,
    ) {
        let first = self.identity.made_as(provider) == 0;
        if let Some(generation) = self.judged(turn, |identity, stage| {
            identity.set(provider, source, fresh, generation, stage)
        }) {
            self.journal.set(provider, source, fresh, generation);
            // docs/spec/runtime/kernel.yaml, Subscribed
            if first {
                for (subscriber, stand) in turn.out.fan.sourced(provider) {
                    if let Some(input) = turn.out.fan.remade(subscriber, stand) {
                        self.watch(turn, CoreInput::Unwatch { watch: subscriber });
                        self.watch(turn, input);
                    }
                }
            }
        }
        self.renamed(turn);
    }

    #[inline(never)]
    pub(crate) fn called(
        &mut self,
        turn: &mut Turn<'_>,
        call: u32,
        mut request: binding::CallRequest,
    ) {
        if let Some(mut trace) = turn.out.traced() {
            trace.call(CallId::Made(call), &request);
        }
        self.coordinate(turn);
        if let Some(landed) = request.landed.and_then(|landed| u64::try_from(landed).ok()) {
            turn.out.acks.named(CallId::Made(call), landed, false);
            if let Some(client) = provider_of(&request.stand) {
                turn.out.acks.applied(client, landed);
            }
            self.floored(turn);
        }
        turn.out.call(CallId::Made(call), &request.stand);
        let replay = request.replay.take();
        match self.tabs.scope.receipt(CallId::Made(call), replay.clone()) {
            Claim::Bare => {}
            Claim::Keeps(kept) => {
                request.replay = Some(kept);
                turn.out.track(CallId::Made(call));
            }
            Claim::Joins(original) => {
                request.replay = replay.map(|replay| storage::RunCall {
                    carried: true,
                    ..replay
                });
                return turn.out.join(original, call, request);
            }
        }
        self.calls.owe(call, request.kind);
        self.order(turn, CoreInput::Call { call, request });
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[inline(never)]
    pub(crate) fn closes(&mut self, turn: &mut Turn<'_>) {
        #[cfg(unix)]
        self.pack_close(turn);
        self.setup_close(turn);
        let open = turn.life.is_open();
        self.notice(turn);
        turn.life.closes();
        self.receipts(turn, Receipt::Flush);
        self.hosted.stir();
        if open && !turn.life.ending() {
            self.end_firsts(turn);
            self.close_client();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Found
    pub(crate) fn end_firsts(&mut self, turn: &mut Turn<'_>) {
        if !turn.life.carrying() {
            let refused = failed(&turn.life.refused().into());
            for watch in turn.out.end_firsts(&refused) {
                self.watch(turn, CoreInput::Unwatch { watch });
            }
            return;
        }
        for (watch, call) in turn.out.carry_firsts() {
            match self
                .watches
                .request(watch)
                .or_else(|| self.hosted.request(watch))
            {
                Some(request) => self.calls.set_aside(call, request),
                None => self.refuse(turn, call),
            }
            self.watch(turn, CoreInput::Unwatch { watch });
        }
    }
}
