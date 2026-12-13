//! docs/spec/runtime/kernel.yaml, Subscribed

use crate::fan::{FIRST, Joined, Left};
use binding::CoreInput;

use super::{ClientState, Core, failed, operations, stage};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Fan
    pub(super) fn watch(&mut self, input: CoreInput) {
        if let Some(mut trace) = self.outbox.traced() {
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
        let input = match input {
            CoreInput::Watch {
                watch: subscriber,
                provider,
                mut request,
                hosted,
            } if subscriber & FIRST == 0 => {
                let asked = provider;
                let provider = self.identity.made_as(provider);
                if provider == 0 {
                    if asked != 0 {
                        self.outbox
                            .fan
                            .early(subscriber, asked, request.clone(), hosted);
                    }
                    request.stand = binding::Stand::Any;
                }
                match self
                    .outbox
                    .fan
                    .join((subscriber, asked), provider, &request, hosted)
                {
                    Joined::Opened(watch) => CoreInput::Watch {
                        watch,
                        provider,
                        request,
                        hosted,
                    },
                    Joined::Shared { watch, scoped } => {
                        self.outbox.reach(watch, asked);
                        self.outbox.leases();
                        if scoped.is_some_and(|hosted| self.scoped(watch, hosted)) {
                            self.outbox.rescoped(subscriber);
                        } else {
                            self.outbox.joined(subscriber);
                        }
                        return;
                    }
                    Joined::Held => return,
                }
            }
            CoreInput::Unwatch { watch: subscriber } if subscriber & FIRST == 0 => {
                let left = self.outbox.fan.leave(subscriber);
                self.outbox.leases();
                match left {
                    Left::Closed(watch) => CoreInput::Unwatch { watch },
                    Left::Stays { watch, scoped } => {
                        if let Some(hosted) = scoped {
                            self.scoped(watch, hosted);
                        }
                        return;
                    }
                    Left::Unknown => return,
                }
            }
            input => input,
        };
        self.open_watch(input);
    }

    /// docs/spec/runtime/kernel.yaml, Subscribed; docs/spec/queries/watches.yaml, Joined
    pub(super) fn scoped(&mut self, watch: u32, hosted: bool) -> bool {
        self.watches
            .scoped(watch, hosted, &mut self.outbox)
            .unwrap_or_else(|| hosted && self.routing() && self.watches.replicating())
    }

    /// docs/spec/runtime/tabs.yaml, Leave
    pub(super) fn depart(&mut self, provider: u32) {
        let departed = self.outbox.fan.depart(provider);
        self.outbox.leases();
        for left in departed {
            match left {
                Left::Closed(watch) if self.routing() => {
                    self.unrouted.push(CoreInput::Unwatch { watch });
                }
                Left::Closed(watch) if self.hosted.unwatch(watch) => {
                    if let ClientState::Active(client) = &mut self.client {
                        client.unsubscribe(watch);
                    }
                }
                Left::Closed(watch) => self
                    .watches
                    .unwatch(watch, (&mut self.outbox, &mut self.broken)),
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
    pub(super) fn open_watch(&mut self, input: CoreInput) {
        if self.routing() {
            return self.unrouted.push(input.owned());
        }
        match input {
            CoreInput::Watch { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.absent(&request.name)) =>
            {
                let at = self.watches.at();
                let refused = failed(&crate::handlers::missing(&request.name));
                self.outbox.answer(
                    (&self.store, &mut self.broken),
                    watch,
                    Some((at, Some(refused))),
                );
            }
            CoreInput::Watch { watch, request, .. }
                if self
                    .handlers
                    .as_ref()
                    .is_some_and(|handlers| handlers.hosted(&request.name)) =>
            {
                self.hosted_watch(watch, request);
            }
            CoreInput::Unwatch { watch } if self.hosted.unwatch(watch) => {
                if let ClientState::Active(client) = &mut self.client {
                    client.unsubscribe(watch);
                }
            }
            input => self
                .watches
                .take(input, (&mut self.outbox, &mut self.broken)),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(super) fn routing(&self) -> bool {
        let placing = cfg_select! {
            unix => self.served.is_some(),
            _ => false,
        };
        let installing = self.setup.as_ref().is_some_and(|setup| !setup.answered());
        self.handlers.is_none() && (placing || installing)
    }

    /// docs/spec/runtime/kernel.yaml, Dispatched
    pub(crate) fn route(&mut self) {
        if self.unrouted.is_empty() || self.routing() {
            return;
        }
        for mut input in std::mem::take(&mut self.unrouted) {
            if let CoreInput::Watch { watch, hosted, .. } = &mut input {
                *hosted = self.outbox.fan.hosted(*watch).unwrap_or(*hosted);
            }
            self.open_watch(input);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Admitted
    #[inline(never)]
    pub(super) fn token(&mut self, input: CoreInput) {
        let CoreInput::Token { op, token, failure } = input else {
            return;
        };
        if failure.is_none() {
            self.session_token = token.clone().filter(|token| !token.is_empty());
        }
        let Some(provider) = operations(&mut self.client).admitted(op) else {
            return self.give(CoreInput::Token { op, token, failure });
        };
        let mut stage = stage(
            (&self.store, &mut self.broken),
            &mut self.client,
            &mut self.calls,
            &mut self.outbox,
            &mut self.watches,
            &self.tally,
        );
        self.identity.token(
            provider,
            op,
            failure.map_or(Ok(token), |failure| Err(failure.message)),
            self.replication.mismatched(),
            &mut stage,
        );
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    #[inline(never)]
    pub(super) fn give(&mut self, input: CoreInput<'_>) {
        if let CoreInput::Network { online } = input {
            self.network(online);
            self.peers.network(online);
        }
        match input {
            input @ CoreInput::Uploaded { .. } if matches!(self.client, ClientState::Idle(_)) => {
                self.posted.push_back(input.owned());
            }
            CoreInput::Network { online } if matches!(self.client, ClientState::Idle(_)) => {
                operations(&mut self.client).network(online);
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
