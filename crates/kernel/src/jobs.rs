//! docs/spec/runtime/kernel.yaml, Leased

use binding::{CallKind, CallRequest, Stand};

use crate::handlers::{Done, Pins, Ran, Runner, system_row};
use crate::open::Open;
use crate::quoted::Recorded;
use crate::runs::answer_of;
use crate::schedule::Outcome;
use crate::turn::Turn;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn expire_jobs(&mut self, turn: &mut Turn<'_>) {
        if self.handlers.is_none() {
            return;
        }
        self.schedule
            .expire(turn.now, turn.store, &self.calls, &mut turn.budget.broken);
        self.jobs_written();
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn jobs_written(&mut self) {
        let written = self.schedule.take_written();
        if !written.is_empty() {
            let change = binding::WatchChange {
                tables: Vec::new(),
                rows: written
                    .into_iter()
                    .map(|job| system_row("_scheduled_jobs", job))
                    .collect(),
            };
            self.watches.moved(&change);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) fn run_job(&mut self, turn: &mut Turn<'_>) {
        if self.handlers.is_none() || !turn.life.is_open() {
            return;
        }
        let leased =
            self.schedule
                .serve(turn.now, turn.store, &self.calls, &mut turn.budget.broken);
        let Some((job, partition)) = leased else {
            return self.jobs_written();
        };
        let request = CallRequest {
            kind: match job.kind {
                storage::ScheduledFunctionKind::Mutation => CallKind::Mutation,
                storage::ScheduledFunctionKind::Action => CallKind::Action,
            },
            name: job.name.clone(),
            args: job.args.encode(),
            stand: Stand::Any,
            internal: true,
            replay: None,
            job: Some(job.job_id.clone()),
            landed: None,
        };
        let partition = partition.to_owned();
        #[cfg(feature = "counters")]
        self.stood();
        self.jobs_written();
        let identity = self.calls.identity();
        let advanced = self.start_call(
            turn,
            Runner::Job,
            &request,
            identity,
            partition,
            (Pins::default(), None),
            None,
        );
        self.absorb(turn, advanced);
    }

    /// docs/spec/runtime/kernel.yaml, Leased, Recorded; docs/spec/fields/sealed.yaml, Quoted
    pub(crate) fn job_ended(&mut self, turn: &mut Turn<'_>, ran: Ran) {
        let Some(kind) = self.schedule.running() else {
            return;
        };
        let outcome = match (ran.done, kind) {
            (Done::Unread(error), storage::ScheduledFunctionKind::Mutation) => {
                return self.schedule.unread(error, &mut turn.budget.broken);
            }
            (Done::Refused(_), _) => return self.schedule.refused(),
            // docs/spec/fields/sealed.yaml, Quoted
            (done, kind) => match (Recorded::of(&answer_of(done), ran.opened), kind) {
                (Some(recorded), _) => Outcome::Failed(recorded),
                (None, storage::ScheduledFunctionKind::Mutation) => Outcome::Committed,
                (None, storage::ScheduledFunctionKind::Action) => Outcome::Completed,
            },
        };
        self.schedule.finished(
            turn.now,
            turn.store,
            &self.calls,
            outcome,
            &mut turn.budget.broken,
        );
        self.jobs_written();
    }
}
