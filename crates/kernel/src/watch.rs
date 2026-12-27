//! docs/spec/runtime/kernel.yaml, Subscribed

use std::sync::Arc;

use binding::{CallRequest, CoreInput};

use crate::client::ClientState;
use crate::failed;
use crate::fan::{FIRST, Joined, Left};
use crate::open::Open;
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Subscribed
pub(crate) enum Routed {
    Open {
        watch: u32,
        provider: u32,
        request: Arc<CallRequest>,
        hosted: bool,
    },
    Close {
        watch: u32,
    },
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    pub(crate) fn watch(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        if let Some(mut trace) = turn.out.traced() {
            match &input {
                CoreInput::Watch {
                    watch,
                    request,
                    hosted,
                    ..
                } if watch & FIRST == 0 => trace.watch(*watch, request, *hosted),
                CoreInput::Unwatch { watch } => trace.unwatched(*watch),
                _ => {}
            }
        }
        let routed = match input {
            CoreInput::Watch {
                watch: subscriber,
                provider,
                mut request,
                hosted,
            } if subscriber & FIRST == 0 => {
                let asked = provider;
                let provider = self.identity.made_as(provider);
                if provider == 0 {
                    let stand = std::mem::replace(&mut request.stand, binding::Stand::Any);
                    if asked != 0 {
                        turn.out.fan.early(subscriber, asked, stand);
                    }
                }
                let request = Arc::new(request);
                match turn
                    .out
                    .fan
                    .join((subscriber, asked), provider, &request, hosted)
                {
                    Joined::Opened(watch) => Routed::Open {
                        watch,
                        provider,
                        request,
                        hosted,
                    },
                    Joined::Shared { watch, scoped } => {
                        turn.out.reach(watch, asked);
                        turn.out.leases();
                        if scoped.is_some_and(|hosted| self.scoped(watch, hosted)) {
                            turn.out.rescoped(subscriber);
                        } else {
                            turn.out.joined(subscriber);
                        }
                        return;
                    }
                    Joined::Held => return,
                }
            }
            CoreInput::Unwatch { watch: subscriber } if subscriber & FIRST == 0 => {
                let left = turn.out.fan.leave(subscriber);
                turn.out.leases();
                match left {
                    Left::Closed(watch) => Routed::Close { watch },
                    Left::Stays { watch, scoped } => {
                        if let Some(hosted) = scoped {
                            self.scoped(watch, hosted);
                        }
                        return;
                    }
                    Left::Unknown => return,
                }
            }
            CoreInput::Watch {
                watch,
                provider,
                request,
                hosted,
            } => Routed::Open {
                watch,
                provider,
                request: Arc::new(request),
                hosted,
            },
            CoreInput::Unwatch { watch } => Routed::Close { watch },
            _ => return,
        };
        self.open_watch(turn, routed);
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Joined
    pub(crate) fn scoped(&mut self, watch: u32, hosted: bool) -> bool {
        let Some(request) = self.watches.request(watch) else {
            return hosted && self.routing() && self.replicates();
        };
        let hosted = hosted && !self.local(&request.name);
        let command = self.watches.scoped(watch, hosted);
        let scoped = command.is_some();
        self.command(command);
        scoped
    }

    /// docs/spec/runtime/dispatch.yaml, Registered
    fn local(&self, name: &str) -> bool {
        self.handlers
            .as_ref()
            .is_some_and(|handlers| handlers.local(name))
    }

    /// docs/spec/sync/pages.yaml, Watch, Closed
    fn command(&mut self, command: Option<remote::Command>) {
        if let (Some(command), ClientState::Active(client)) = (command, &mut self.client) {
            client.command(command);
        }
    }

    /// docs/spec/runtime/tabs.yaml, Leave
    pub(crate) fn depart(&mut self, turn: &mut Turn<'_>, provider: u32) {
        let departed = turn.out.fan.depart(provider);
        turn.out.leases();
        for left in departed {
            match left {
                Left::Closed(watch) if self.routing() => {
                    self.watches.unrouted.push(Routed::Close { watch });
                }
                Left::Closed(watch) if self.hosted.unwatch(watch) => {
                    if let ClientState::Active(client) = &mut self.client {
                        client.unsubscribe(watch);
                    }
                }
                Left::Closed(watch) => {
                    let command = self.watches.unwatch(
                        watch,
                        (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer),
                    );
                    self.command(command);
                }
                Left::Stays {
                    watch,
                    scoped: Some(hosted),
                } => {
                    self.scoped(watch, hosted);
                }
                Left::Stays { scoped: None, .. } | Left::Unknown => {}
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Sessioned
    pub(crate) fn open_watch(&mut self, turn: &mut Turn<'_>, routed: Routed) {
        if self.routing() {
            return self.watches.unrouted.push(routed);
        }
        match routed {
            Routed::Open { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.absent(&request.name)) =>
            {
                let at = self.watches.at();
                let refused = failed(&crate::handlers::missing(&request.name));
                turn.out.answer(
                    (turn.store, &mut turn.budget.broken, &mut self.sealer),
                    watch,
                    (Some((at, Some(refused))), false),
                );
            }
            Routed::Open { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.hosted(&request.name)) =>
            {
                self.hosted_watch(turn, watch, &request);
            }
            Routed::Close { watch } if self.hosted.unwatch(watch) => {
                if let ClientState::Active(client) = &mut self.client {
                    client.unsubscribe(watch);
                }
            }
            Routed::Open {
                watch,
                provider,
                request,
                hosted,
            } => {
                let hosted = hosted && !self.local(&request.name);
                let client = match &self.client {
                    ClientState::Active(client) => Some(client),
                    ClientState::Idle(_) => None,
                };
                let command = self.watches.watch(
                    watch,
                    provider,
                    request,
                    hosted,
                    &|query| {
                        client.is_some_and(|client| storage::room::Covers::covers(client, query))
                    },
                    (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer),
                );
                match command {
                    Ok(command) => self.command(command),
                    Err(error) => turn.budget.broken.fail(error.into()),
                }
            }
            Routed::Close { watch } => {
                let command = self.watches.unwatch(
                    watch,
                    (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer),
                );
                self.command(command);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn routing(&self) -> bool {
        self.handlers.is_none() && (self.install.placing() || self.install.installing())
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn route(&mut self, turn: &mut Turn<'_>) {
        if self.routing() {
            return;
        }
        for mut routed in std::mem::take(&mut self.watches.unrouted) {
            if let Routed::Open { watch, hosted, .. } = &mut routed {
                *hosted = turn.out.fan.hosted(*watch).unwrap_or(*hosted);
            }
            self.open_watch(turn, routed);
        }
        self.recover(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    #[inline(never)]
    pub(crate) fn token(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        let CoreInput::Token { op, token, failure } = input else {
            return;
        };
        if failure.is_none() {
            self.replication.session_token = token.clone().filter(|token| !token.is_empty());
        }
        let Some(provider) = self.client.operations_mut().admitted(op) else {
            let link = match &mut self.client {
                ClientState::Active(client) => client.answered(op),
                ClientState::Idle(_) => None,
            };
            if failure.is_none()
                && let Some((source, forced)) = link
            {
                let named = token.as_deref().filter(|token| !token.is_empty());
                self.judged(turn, |identity, stage| {
                    identity.linked(source, (forced, named), stage);
                });
                self.renamed(turn);
            }
            return self.give(CoreInput::Token { op, token, failure });
        };
        let deployed = self.configured();
        let result = failure.map_or(Ok(token), |failure| Err(failure.message));
        self.judged(turn, |identity, stage| {
            identity.token(provider, op, (result, deployed), stage);
        });
        self.renamed(turn);
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[inline(never)]
    pub(crate) fn give(&mut self, input: CoreInput<'_>) {
        if let CoreInput::Network { online } = input {
            self.network(online);
            self.peers.network(online);
        }
        match input {
            CoreInput::Uploaded { op, reply, failure }
                if matches!(self.client, ClientState::Idle(_)) =>
            {
                self.client
                    .operations_mut()
                    .answer(op, &crate::client::uploaded(reply, failure));
            }
            CoreInput::Network { online } if matches!(self.client, ClientState::Idle(_)) => {
                self.client.operations_mut().network(online);
            }
            CoreInput::Connected { .. }
            | CoreInput::Closed { .. }
            | CoreInput::Token { .. }
            | CoreInput::Downloaded { .. }
                if matches!(self.client, ClientState::Idle(_)) =>
            {
                if let ClientState::Idle(operations) = &mut self.client {
                    operations.discard();
                }
            }
            input => {
                if let ClientState::Active(client) = &mut self.client {
                    client.give(input);
                }
            }
        }
    }
}
