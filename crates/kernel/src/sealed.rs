//! docs/spec/runtime/kernel.yaml, Turn, Owes; docs/spec/sync/keys.yaml, Recovery; docs/spec/sync/sealer.yaml, Stood

use binding::{CoreEffect, WatchChange};

use crate::client::{Client, ClientState};
use crate::open::Open;
use crate::sealer::{self, Deployment, Stance, Withheld};
use crate::turn::Turn;

impl Open {
    /// docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/sync/peers.yaml, Keyrings
    pub(crate) fn linked_keys(&mut self, turn: &mut Turn<'_>) {
        let (peers, sealing) = (&mut self.peers, &mut self.sealing);
        let sealer = &mut self.sealer;
        let linked = turn
            .budget
            .broken
            .read(turn.store, &mut turn.budget.slots.linked, |step| {
                peers.keyrings(step, sealing, sealer)
            });
        if let Some((linked, moved)) = linked {
            self.rendered(turn, moved);
            if linked {
                self.unseal(turn);
            }
        }
    }

    /// docs/spec/fields/sealed.yaml, Unkeyed, Served
    pub(crate) fn unseal(&mut self, turn: &mut Turn<'_>) {
        turn.out
            .unsealed((turn.store, &mut turn.budget.broken, &mut self.sealer));
        self.calls.landed();
        self.hosted.keyed();
        if self.sealer.file_waited() {
            let rereads = self.watches.reread(None);
            self.tally.reread(rereads);
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed, Stood; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn stand_keys(&mut self, turn: &mut Turn<'_>) {
        let seed = self.slot.seed(turn.store);
        let mut left = Vec::new();
        let loaded = self.sealer.stand(
            turn.store,
            (&mut turn.budget.broken, &mut turn.budget.slots.keys),
            seed,
            self.calls.changes(),
            &mut |withheld| left.push(withheld),
        );
        let mut unsent = None;
        for withheld in left {
            match withheld {
                Withheld::Publish { watch, .. } => {
                    let unsent = *unsent.get_or_insert_with(|| self.watches.unsent());
                    let sinks = (&mut *turn.out, &mut turn.budget.broken, &mut self.sealer);
                    self.watches.unlocked(watch, unsent, sinks);
                }
                Withheld::Settle { call, answer } => turn.out.delivered(call, answer),
            }
        }
        if let Some(failure) = self.slot.seedless(turn.store) {
            self.sealer.seedless(failure);
        }
        // docs/spec/fields/sealed.yaml, Unkeyed
        let unslotted = self.slot.refused(turn.store) && self.sealer.unslotted();
        let reached = self.reach_keys();
        if loaded || reached || unslotted {
            self.unseal(turn);
        }
    }

    /// docs/spec/sync/sealer.yaml, Needed, Stood
    pub(crate) fn reach_keys(&mut self) -> bool {
        let keying = self.slot.answering(&self.store);
        // docs/spec/sync/sealer.yaml, Needed, Stood
        let deployment = match (self.reaches(), self.replication.attached()) {
            (false, _) => Deployment::Unreached,
            (true, false) => Deployment::Reached,
            (true, true) => Deployment::Identified,
        };
        self.sealer.reached(Stance { deployment, keying })
    }

    /// docs/spec/runtime/kernel.yaml, Owes; docs/spec/sync/keys.yaml, Recovery, Unlocked; docs/spec/storage/maintenance.md, Unit
    #[inline(never)]
    pub(crate) fn recovery(&mut self, turn: &mut Turn<'_>) -> bool {
        let mut rooting = false;
        match self.sealer.recovery_wanted() {
            Some(wanted @ (sealer::Wanted::Mint(root) | sealer::Wanted::Show(root))) => {
                let mint = matches!(wanted, sealer::Wanted::Mint(_));
                let code = self
                    .slot
                    .recover(&root, mint, turn.store, &mut self.sealing, turn.out);
                rooting = self.sealer.slotted(&root, code);
            }
            Some(sealer::Wanted::Renew(root)) => {
                self.slot.renew(&root, turn.out);
                rooting = self.sealer.slotted(&root, None);
            }
            Some(sealer::Wanted::Leave) => self.slot.leave(turn.out),
            None => {}
        }
        let mut shares = sealer::Shares::default();
        let sealer = &mut self.sealer;
        turn.budget
            .broken
            .read(turn.store, &mut turn.budget.slots.present, |step| {
                sealer.present(step, &mut shares)
            });
        for (link, token) in shares.0 {
            turn.out.effect(&CoreEffect::Share { link, token });
        }
        if !self.sealer.restated() {
            return rooting;
        }
        let change = WatchChange {
            tables: vec![sealer::KEYS.to_owned()],
            rows: Vec::new(),
        };
        self.watches.moved(&change);
        self.calls.landed();
        self.hosted.keyed();
        rooting || self.watches.owing() || self.calls.owed()
    }

    /// docs/spec/runtime/kernel.yaml, Turn, Owes, Listened, Slotted
    #[inline(never)]
    pub(crate) fn turn_peers(&mut self, turn: &mut Turn<'_>) -> bool {
        let mut busy = false;
        self.slot.stand(
            turn.store,
            (&mut turn.budget.broken, &mut turn.budget.slots.slot),
            &mut self.sealing,
            turn.out,
        );
        turn.out.marker(self.slot.marker(turn.store));
        // docs/spec/runtime/kernel.yaml, Turn
        if self.reach_keys() {
            turn.out
                .unsealed((turn.store, &mut turn.budget.broken, &mut self.sealer));
            self.calls.landed();
            self.hosted.keyed();
        }
        if self.recovery(turn) {
            busy = true;
        }
        let turned = self
            .decide(
                turn,
                |slots| &mut slots.peer_turn,
                |open, turn, step| {
                    open.peers.turn(
                        turn.now,
                        (&open.store, step),
                        &open.slot,
                        // docs/spec/runtime/kernel.yaml, Listened
                        open.replication.runtime().map(|(contract, named)| {
                            let installed = open.handlers.as_ref().map(|pack| pack.hashes().0);
                            (contract, installed.unwrap_or(named))
                        }),
                        (
                            turn.out,
                            &mut open.sealer,
                            open.client.active().and_then(Client::paged),
                        ),
                    )
                },
            )
            .landed();
        // docs/spec/runtime/kernel.yaml, Broken
        let turned = turned.and_then(|listed| {
            self.decide(
                turn,
                |slots| &mut slots.peer_drain,
                |open, turn, step| open.peers.drain(step, turn.out, &mut open.sealer),
            )
            .landed()
            .map(|moved| (listed, moved))
        });
        self.decide(
            turn,
            |slots| &mut slots.peer_report,
            |open, turn, step| {
                open.reports
                    .turn(step, &mut open.peers, (turn.out, &mut open.sealer))
            },
        );
        let turned = turned.map(|(listed, moved)| (listed, self.rendered(turn, moved)));
        match turned {
            // docs/spec/runtime/kernel.yaml, Owes
            Some((true, _)) if matches!(self.client, ClientState::Active(_)) => busy = true,
            Some((_, rendered)) if rendered || self.sealer.keyed() => {
                busy = true;
            }
            Some(_) | None => {}
        }
        busy
    }
}
