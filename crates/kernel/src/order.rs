//! docs/spec/runtime/kernel.yaml, Gated, Driven; docs/spec/storage/outbox.md, Parked

use std::collections::BTreeSet;

use binding::{CallKind, CallRequest, CoreAnswer, CoreInput};
use value::Value;

use crate::calls::{Account, Author, CallId};
use crate::failed;
use crate::identity::Subject;
use crate::open::Open;
use crate::quoted::Told;
use crate::reconcile::Reopen;
use crate::turn::Turn;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Driven, Gated
    pub(crate) fn order(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        if let CoreInput::Abandon { call } = &input {
            let call = CallId::Made(*call);
            if self.hosted.abandon(call) {
                turn.out.forget(call);
            }
            if let Some(watch) = turn.out.abandon(call) {
                self.watch(turn, CoreInput::Unwatch { watch });
            }
        }
        if turn.life.carrying() {
            match input.owned() {
                CoreInput::Call { call, request } => {
                    self.carry_call(turn, CallId::Made(call), request, None);
                }
                input => {
                    if let Some(held) = turn.life.held() {
                        held.inputs.push(input);
                    }
                }
            }
            return;
        }
        let before = self.calls.moves();
        let mut refused = (!turn.life.is_open()).then(|| failed(&turn.life.refused().into()));
        let mut bound = None;
        let made = match &input {
            CoreInput::Call { request, .. } if refused.is_none() => {
                crate::provider_of(&request.stand).and_then(|provider| {
                    self.identity
                        .account(provider, self.calls.standing().identity.as_ref())
                })
            }
            _ => None,
        };
        let replicated = match &input {
            CoreInput::Call { request, .. } => self.replicated(request),
            _ => false,
        };
        // docs/spec/sync/auth/switch.yaml, Refused; docs/spec/runtime/kernel.yaml, Gated
        if refused.is_none()
            && replicated
            && let CoreInput::Call { request, .. } = &input
            && request.kind == CallKind::Mutation
            && let Some(maker) = crate::provider_of(&request.stand)
                .and_then(|provider| self.identity.given(provider).cloned())
        {
            refused = Some(self.keep_given(turn, request, &maker));
        }
        // docs/spec/runtime/kernel.yaml, Gated, Admitted; docs/spec/storage/outbox.md, Parked
        if refused.is_none()
            && let CoreInput::Call { call, request } = &input
            && request.kind == CallKind::Mutation
            && (self.calls.gates(&request.stand, made.as_ref())
                || (self.halted() && self.calls.refuses(&request.stand)))
            && crate::provider_of(&request.stand).is_some()
        {
            let call = CallId::Made(*call);
            let account = made.as_ref().and_then(Account::record);
            if !self.lay(turn, (call, made.as_ref()), request, &|receipt| {
                storage::Outcome::Gated {
                    receipt,
                    account: account.clone(),
                }
            }) {
                return self.entered(turn, before);
            }
            bound.clone_from(&made);
        }
        // docs/spec/runtime/kernel.yaml, Gated
        if matches!(made, Some(Account::Nobody)) {
            bound = made;
        }
        self.calls.take(
            input,
            (bound, replicated),
            refused.as_ref(),
            (turn.store, &mut turn.budget.broken, &mut self.sealer),
            turn.out,
        );
        self.entered(turn, before);
    }

    /// docs/spec/sync/auth/switch.yaml, Refused; docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn keep_given(
        &mut self,
        turn: &mut Turn<'_>,
        request: &CallRequest,
        maker: &storage::Maker,
    ) -> CoreAnswer {
        match turn.receipted(request) {
            Ok(Some(answer)) => return answer,
            Ok(None) => {}
            Err(error) => return failed(&error.into()),
        }
        let answer = crate::calls::signed_out();
        let told = Told::of(answer.clone(), self.quotes(request));
        let Some(handlers) = self.handlers.as_mut().filter(|_| request.job.is_none()) else {
            return answer;
        };
        let (Some((durable, _)), Ok(mut args @ Value::Object(_)), Some(recorded)) = (
            handlers.push(&request.name),
            Value::decode(&request.args),
            told.recorded(),
        ) else {
            return answer;
        };
        let (code, failure) = recorded.kept();
        let receipt = crate::handlers::record(&recorded.clone().failure());
        let mut kept = Vec::new();
        let author = match maker {
            storage::Maker::Held(partition) => Author::Stands(partition.clone()),
            storage::Maker::Unheld { .. } => Author::Elsewhere,
            storage::Maker::Unnamed(_) => Author::Unnamed,
        };
        let sealing = (request.name.as_str(), &author);
        let stored = self.seal_stored(turn, sealing, &mut args, &mut |step, args| {
            kept = step.lifecycle().outbox().refused(
                maker,
                (&durable, &request.name, args),
                (code, &failure),
            )?;
            // docs/spec/runtime/tabs.yaml, Receipt
            request.replay.as_ref().map_or(Ok(()), |replay| {
                step.writes()
                    .receipt()
                    .answer(&replay.owner, &replay.mutation_id, Err(&receipt))
            })
        });
        self.rows_kept(kept);
        stored.map_or_else(|failure| failed(&failure), |()| answer)
    }

    /// docs/spec/runtime/kernel.yaml, Lent
    pub(crate) fn entered(&mut self, turn: &mut Turn<'_>, before: u32) {
        let entered = self.calls.moves() != before;
        if self.carry.reopen == Reopen::Held {
            let stood = self
                .identity
                .holder()
                .is_some_and(|(provider, _)| self.identity.stood(provider));
            if entered || stood {
                self.carry.reopen = Reopen::Judged;
            }
            if stood && !entered {
                self.fence_left(turn, Vec::new());
            }
        }
        if entered {
            self.files.urls.keep(Some(self.calls.partition()));
        }
        if entered {
            self.regate(turn, None);
            self.fence_left(turn, Vec::new());
            self.drop_stages(turn);
            self.carry(turn);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn renamed(&mut self, turn: &mut Turn<'_>) {
        let renamed = self.calls.renamed();
        if !renamed.is_empty() {
            self.regate(turn, Some(&renamed));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gated; docs/spec/storage/outbox.md, Parked
    pub(crate) fn regate(&mut self, turn: &mut Turn<'_>, only: Option<&BTreeSet<CallId>>) {
        type Gated = (
            CallId,
            String,
            (String, Value),
            Option<(String, String)>,
            Option<(String, String)>,
            Option<Author>,
        );
        let calls: Vec<_> = match only {
            Some(only) => self.calls.gated_of(only),
            None => self.calls.gated().collect(),
        };
        let mut unkept = Vec::new();
        let gated: Vec<Gated> = calls
            .into_iter()
            .filter_map(|(call, request, account)| {
                // docs/spec/fields/sealed.yaml, Relaid
                let Some((durable, laid)) = turn.out.kept(call) else {
                    // docs/spec/runtime/kernel.yaml, Gated
                    if only.is_some() && !turn.out.lays(call) {
                        unkept.push((call, request.clone(), account.cloned()));
                    }
                    return None;
                };
                let account = account.and_then(Account::record);
                let receipt = request.replay.as_ref().map(crate::hosted::kept);
                let name = request.name.clone();
                let (args, author) = self
                    .unsealed(turn, (&name, durable, laid), account.as_ref())
                    .map_or_else(
                        || (laid.clone(), None),
                        |(args, author)| (args, Some(author)),
                    );
                Some((
                    call,
                    durable.to_owned(),
                    (name, args),
                    receipt,
                    account,
                    author,
                ))
            })
            .collect();
        for (call, durable, (name, mut args), receipt, account, author) in gated {
            let outcome = storage::Outcome::Gated { receipt, account };
            let regated = |step: &storage::Step<'_>, args: &Value| {
                step.lifecycle()
                    .outbox()
                    .regate(&durable, (&name, args), &outcome)
            };
            let stored = if let Some(author) = &author {
                self.seal_stored(turn, (&name, author), &mut args, &mut |step, args| {
                    regated(step, args)
                })
                .map(|()| turn.out.relay(call, args))
            } else {
                turn.stored(&mut |step| regated(step, &args))
                    .map_err(binding::Failure::from)
            };
            if let Err(failure) = stored {
                self.calls.unblock(call);
                self.settle(turn, call, CoreAnswer::Failed { failure });
            }
        }
        for (call, request, account) in unkept {
            let record = account.as_ref().and_then(Account::record);
            let laid = self.lay(turn, (call, account.as_ref()), &request, &|receipt| {
                storage::Outcome::Gated {
                    receipt,
                    account: record.clone(),
                }
            });
            if !laid {
                self.calls.unblock(call);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Relaid
    pub(crate) fn unsealed(
        &self,
        turn: &Turn<'_>,
        (name, durable, laid): (&str, &str, &Value),
        account: Option<&(String, String)>,
    ) -> Option<(Value, Author)> {
        let Value::Object(object) = laid else {
            return None;
        };
        let given = turn.out.given(durable)?;
        if storage::marks(object)
            .iter()
            .all(|(_, mark)| *mark != Value::Null)
            || !self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.covers(&self.sealer, name, object))
        {
            return None;
        }
        let (issuer, subject) = account?;
        let account = Account::Named(Subject::new(issuer.clone(), subject.clone()));
        let args = Value::decode(&given.args).ok()?;
        Some((args, self.calls.author(&given.stand, Some(&account))))
    }
}
