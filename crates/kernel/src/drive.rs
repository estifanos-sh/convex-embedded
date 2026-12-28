//! docs/spec/runtime/kernel.yaml, Turn, Driven, Supervised

use std::borrow::Cow;

use binding::CoreEffect;
use remote::link::room::Moved;

use crate::client::{Arrived, ClientState, Looked, Report};
use crate::open::Open;
use crate::turn::Turn;

impl Open {
    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn frame<'a>(
        &mut self,
        turn: &mut Turn<'_>,
        socket: u32,
        text: Cow<'a, str>,
        frames: &mut Vec<Arrived<'a>>,
    ) {
        match &mut self.client {
            ClientState::Active(client) => frames.push(client.arrive(socket, text)),
            ClientState::Idle(operations) => {
                turn.out.effect(&CoreEffect::Taken { socket });
                operations.discard();
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn keep(&mut self, turn: &mut Turn<'_>, frames: Vec<Arrived<'_>>) {
        if let ClientState::Active(client) = &mut self.client {
            client.hold(frames);
        } else {
            for (_, socket, _) in frames {
                turn.out.effect(&CoreEffect::Taken { socket });
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Driven
    pub(crate) fn negotiated(
        &mut self,
        turn: &mut Turn<'_>,
        session: Option<(u32, u32)>,
        accepted: &[remote::AcceptedIdentity],
    ) {
        if accepted.is_empty() {
            return;
        }
        for accepted in accepted {
            self.identity.accept(session, accepted);
        }
        self.decide(
            turn,
            |slots| &mut slots.admit,
            |open, turn, step| open.judged(turn, |identity, stage| identity.settle(step, stage)),
        );
    }

    /// docs/spec/sync/auth/switch.yaml, Refused
    pub(crate) fn signed_out(&mut self, turn: &mut Turn<'_>, session: Option<(u32, u32)>) {
        self.judged(turn, |identity, stage| identity.refused(session, stage));
    }

    /// docs/spec/sync/peers.yaml, Replaced
    pub(crate) fn down(&mut self, turn: &mut Turn<'_>) {
        let moved = self.peers.down(turn.store, &mut turn.budget.broken);
        self.rendered(turn, moved);
    }

    /// docs/spec/sync/peers.yaml, Committed, Ranked
    pub(crate) fn rendered(&mut self, turn: &mut Turn<'_>, moved: Moved) -> bool {
        let rendered = !moved.is_empty();
        match &mut self.client {
            ClientState::Active(client) => {
                client.placed(
                    turn.now,
                    moved,
                    (
                        turn.store,
                        &mut *turn.out,
                        &mut self.watches,
                        &mut turn.budget.broken,
                        &mut self.sealer,
                    ),
                );
            }
            ClientState::Idle(_) => {
                self.watches
                    .rendered(&moved.rows, turn.store, &mut turn.budget.broken);
            }
        }
        rendered
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Driven; docs/spec/files/upload.yaml, Answer
    pub(crate) fn offline(&mut self, turn: &mut Turn<'_>, frames: Vec<Arrived<'_>>) {
        let ClientState::Idle(operations) = &mut self.client else {
            return;
        };
        let deferred = self.hosted.barrier();
        turn.budget
            .broken
            .read(turn.store, &mut turn.budget.slots.peer_offline, |store| {
                self.peers.offline(store, deferred)
            });
        // docs/spec/runtime/kernel.yaml, Driven, Reopened; docs/spec/files/upload.yaml, Answer
        for (op, answer) in operations.answers() {
            let reply = answer
                .as_ref()
                .map(|reply| (reply.status, reply.body.as_str()))
                .map_err(String::as_str);
            let now = turn.now;
            let settled =
                turn.budget
                    .broken
                    .read(
                        turn.store,
                        &mut turn.budget.slots.posted,
                        |step| match operations.uploaded(step, now, op, reply) {
                            Ok(()) => Ok(Ok(())),
                            Err(remote::RemoteError::Storage(error)) => Err(error),
                            Err(other) => Ok(Err(other)),
                        },
                    );
            match settled {
                Some(Ok(())) => {}
                Some(Err(other)) => {
                    turn.budget.broken.fail(other.into());
                    break;
                }
                None => break,
            }
        }
        self.keep(turn, frames);
    }

    /// docs/spec/runtime/kernel.yaml, Turn; docs/spec/sync/keys.yaml, Held, Withheld, Borne; docs/spec/storage/end.md, Reopen
    pub(crate) fn online(&mut self, turn: &mut Turn<'_>, frames: Vec<Arrived<'_>>) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let (now, store) = (turn.now, turn.store);
        client.list(now, self.peers.listing(), &mut self.watches);
        client.home(now, self.peers.rooms.asks(), &mut self.watches);
        client.keyed(now, self.slot.told(), &mut self.watches);
        let sealer = &mut self.sealer;
        let shared = turn
            .budget
            .broken
            .read(store, &mut turn.budget.slots.withheld, |step| {
                sealer.withheld(step)
            });
        if let Some(withheld) = shared {
            client.share(
                now,
                (withheld, None),
                (
                    store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
        }
        client.keyrings(
            now,
            (
                store,
                &mut *turn.out,
                &mut self.watches,
                &mut turn.budget.broken,
                &mut self.sealer,
            ),
        );
        client.run(
            now,
            (
                store,
                &mut *turn.out,
                &mut self.watches,
                &mut turn.budget.broken,
                &mut self.sealer,
            ),
            frames,
        );
        self.peers.moved(client.listed());
        // docs/spec/sync/keys.yaml, Held
        let (sealer, sealing) = (&mut self.sealer, &mut self.sealing);
        let mut answered = false;
        let turned = turn
            .budget
            .broken
            .read(store, &mut turn.budget.slots.turned, |step| {
                let answers = client.keyring_answers();
                answered |= !answers.is_empty();
                sealer.turn(step, sealing, answers)
            });
        // docs/spec/storage/end.md, Reopen; docs/spec/sync/remote.yaml, Ended
        if store.ended() {
            client.keyring_answers().clear();
        }
        // docs/spec/sync/keys.yaml, Withheld
        if let Some(withheld) = shared {
            let sealer = &mut self.sealer;
            let again = turn
                .budget
                .broken
                .read(store, &mut turn.budget.slots.withheld, |step| {
                    sealer.withheld(step)
                });
            if let Some(now_withheld) = again.filter(|again| *again != withheld) {
                // docs/spec/sync/keys.yaml, Borne
                client.keyrings(
                    now,
                    (
                        store,
                        &mut *turn.out,
                        &mut self.watches,
                        &mut turn.budget.broken,
                        &mut self.sealer,
                    ),
                );
                client.share(
                    now,
                    (now_withheld, None),
                    (
                        store,
                        &mut *turn.out,
                        &mut self.watches,
                        &mut turn.budget.broken,
                        &mut self.sealer,
                    ),
                );
            }
        }
        if answered {
            self.relisted(turn);
        }
        self.online_landed(turn, turned == Some(true));
        self.paced(turn);
    }

    /// docs/spec/storage/outbox.md, Hidden
    fn relisted(&mut self, turn: &mut Turn<'_>) {
        if let ClientState::Active(client) = &mut self.client
            && self.watches.hiding()
        {
            client.relist(
                turn.now,
                (
                    turn.store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    fn paced(&mut self, turn: &mut Turn<'_>) {
        if let ClientState::Active(client) = &self.client
            && self.watches.hiding()
        {
            let liftable = self.sealer.liftable(turn.store);
            self.watches.paced(client.paced(liftable));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn; docs/spec/sync/keys.yaml, Held
    pub(crate) fn online_landed(&mut self, turn: &mut Turn<'_>, turned: bool) {
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let (now, store) = (turn.now, turn.store);
        let (peers, sealing) = (&mut self.peers, &mut self.sealing);
        let sealer = &mut self.sealer;
        let linked = turn
            .budget
            .broken
            .read(store, &mut turn.budget.slots.linked, |step| {
                peers.keyrings(step, sealing, sealer)
            });
        let linked = linked.is_some_and(|(linked, moved)| {
            client.placed(
                now,
                moved,
                (
                    store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
            linked
        });
        if turned || linked {
            self.unseal(turn);
        }
        let ClientState::Active(client) = &mut self.client else {
            return;
        };
        let moved = self.peers.land(store, client, &mut turn.budget.broken);
        client.placed(
            now,
            moved,
            (
                store,
                &mut *turn.out,
                &mut self.watches,
                &mut turn.budget.broken,
                &mut self.sealer,
            ),
        );
        let deferred = self.hosted.barrier();
        let peers = &mut self.peers;
        let carrying = turn
            .budget
            .broken
            .read(store, &mut turn.budget.slots.peer_carry, |step| {
                peers.carry(step, client, (&self.replication, deferred))
            });
        if let Some(carrying) = carrying.filter(|carrying| !carrying.is_empty()) {
            client.carry(
                now,
                carrying,
                (
                    store,
                    &mut *turn.out,
                    &mut self.watches,
                    &mut turn.budget.broken,
                    &mut self.sealer,
                ),
            );
        }
        let (report, looked) = (client.report(), client.looked());
        self.supervised(turn, report, looked);
    }

    /// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn supervised(&mut self, turn: &mut Turn<'_>, report: Report, looked: Vec<Looked>) {
        let down = (report.tick.as_ref()).is_some_and(|tick| tick.connected == Some(false));
        self.reported(turn, report);
        self.looked(turn, looked);
        if down {
            self.down(turn);
            // docs/spec/mutations/online.yaml, Woken
            self.calls.landed();
        }
    }
}
