//! docs/spec/runtime/kernel.yaml, Found, Watched; docs/spec/queries/watches.yaml, Call

use binding::{CallRequest, CoreInput, Stand};

use crate::calls::CallId;
use crate::client::ClientState;
use crate::fan::FIRST;
use crate::handlers::{Done, Parts, Reads, Runner};
use crate::open::Open;
use crate::turn::Turn;
use crate::watches::Over;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Found; docs/spec/queries/watches.yaml, Call
    pub(crate) fn first_answer(&mut self, turn: &mut Turn<'_>, call: CallId, request: CallRequest) {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("first watch");
        self.watches.next_first = self.watches.next_first.wrapping_add(1) & !FIRST;
        let watch = FIRST | self.watches.next_first;
        turn.out.first(watch, call);
        let provider = match request.stand {
            Stand::Provider { provider } => provider,
            Stand::Any | Stand::Partition { .. } => 0,
        };
        let hosted = self.configured()
            && !self
                .handlers
                .as_ref()
                .is_some_and(|handlers| handlers.local(&request.name));
        self.watch(
            turn,
            CoreInput::Watch {
                watch,
                provider,
                request,
                hosted,
            },
        );
    }

    /// docs/spec/runtime/kernel.yaml, Found
    #[inline(never)]
    pub(crate) fn release_firsts(&mut self, turn: &mut Turn<'_>) {
        for watch in turn.out.answered() {
            self.watch(turn, CoreInput::Unwatch { watch });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Watched, Admitted, Dispatched
    pub(crate) fn run_watches(&mut self, turn: &mut Turn<'_>) {
        // docs/spec/runtime/kernel.yaml, Reopened
        self.notice(turn);
        if self.install.installing() || turn.life.ending() {
            return;
        }
        self.route(turn);
        // docs/spec/files/reads.yaml, Uninstalled
        self.watches
            .fetch((&mut *turn.out, &mut turn.budget.broken, &mut self.sealer));
        while let Some(due) = self.watches.next() {
            #[cfg(feature = "counters")]
            self.stood();
            // docs/spec/runtime/kernel.yaml, Admitted
            let views = crate::provider_of(&due.request.stand)
                .is_some_and(|provider| self.watches.views(provider));
            let outcome = if views || self.calls.serves(&due.request.stand) {
                let identity = self.calls.identity();
                let partition = self.calls.partition().to_owned();
                let mut advanced = self.start_call(
                    turn,
                    Runner::Watch,
                    &due.request,
                    identity,
                    partition,
                    due.pins.clone(),
                    due.args.clone(),
                );
                advanced.settled.pop().and_then(|settled| {
                    let Parts {
                        done, reads, value, ..
                    } = settled.ran.into_parts();
                    // docs/spec/queries/watches.yaml, Learned
                    let reads = reads
                        .map(|reads| *reads)
                        .or_else(|| (due.over != Over::Learn).then(Reads::empty))?;
                    Some((done, value, reads))
                })
            } else if due.over != Over::Learn && self.calls.refuses(&due.request.stand) {
                let refused = Box::new(crate::calls::unadmitted());
                Some((Done::Failed(refused), None, Reads::empty()))
            } else {
                None
            };
            let client = match &self.client {
                ClientState::Active(client) if client.connected() => Some(client),
                ClientState::Active(_) | ClientState::Idle(_) => None,
            };
            let live =
                |query| client.is_some_and(|client| storage::room::Covers::covers(client, query));
            let online: Option<&dyn Fn(value::QueryKey) -> bool> =
                client.is_some().then_some(&live);
            self.watches.ran(
                &due,
                outcome,
                online,
                (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer),
            );
        }
    }
}
