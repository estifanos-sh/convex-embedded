//! docs/spec/sync/peers.yaml, Verdict, Kept, Sent, Unsigned

use std::collections::{BTreeMap, BTreeSet};

use storage::room::{Keep, Order, Room};

use super::draft::Draft;
use super::message::Message;
use super::types::{Principal, statement};
use super::{Author, Verdict};

/// docs/spec/sync/peers.yaml, Union, Kept
#[derive(Clone, Default)]
pub(super) struct Rejection {
    units: BTreeSet<u32>,
    holders: BTreeMap<Author, BTreeSet<u32>>,
}

impl Rejection {
    pub(super) const fn new(units: BTreeSet<u32>) -> Self {
        Self {
            units,
            holders: BTreeMap::new(),
        }
    }

    fn hold(&mut self, device: Author, units: &[u32]) {
        let held = self.holders.entry(device).or_default();
        held.extend(units.iter().filter(|unit| self.units.contains(unit)));
    }

    fn held(&self, device: Author) -> bool {
        self.holders.get(&device) == Some(&self.units)
    }
}

impl Draft<'_> {
    pub(super) fn told(&self, key: &(Author, u32)) -> Option<&Rejection> {
        self.delta.told.get(&self.stream.told, key)
    }

    fn told_keys(&self) -> Vec<(Author, u32)> {
        self.delta
            .told
            .iter(&self.stream.told)
            .map(|(key, _)| *key)
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub(super) fn rejection(&self, order: &Order<'_, '_>, key: (Author, u32)) -> Vec<Verdict> {
        if self.told(&key).is_some() {
            order.facts.verdicts(key.0, key.1)
        } else {
            Vec::new()
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn verdicts(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(far) = self.stream.links.get(&link).map(|peer| peer.author) else {
            return;
        };
        let owed: Vec<(Author, u32)> = self
            .delta
            .told
            .iter(&self.stream.told)
            .filter(|((author, turn), told)| {
                self.vector(link, *author).is_some_and(|held| *turn < held) && !told.held(far)
            })
            .map(|(key, _)| *key)
            .collect();
        for (author, turn) in owed {
            self.verdict(order, link, author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub(super) fn verdict(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        if self.told(&(author, turn)).is_none() || !self.reaches(order.room, link) {
            return;
        }
        for verdict in order.facts.verdicts(author, turn) {
            self.send(
                link,
                Message::Rejected {
                    author,
                    turn,
                    verdict,
                },
            );
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn verdicted(&self, order: &mut Order<'_, '_>, author: Author, turn: u32) {
        if let Some(told) = self.told(&(author, turn)) {
            order.room.withdraw((author, turn), &told.units);
        }
    }

    pub(super) fn retire_all(&mut self, order: &Order<'_, '_>) {
        for key in self.told_keys() {
            self.retire(order, key);
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn retire(&mut self, order: &Order<'_, '_>, key: (Author, u32)) {
        let Some(told) = self.told(&key) else {
            return;
        };
        let me = order.room.me();
        let owed = self
            .members
            .authors()
            .any(|device| *device != me && *device != key.0 && !told.held(*device));
        if owed || order.room.header(key.0, key.1).is_some() {
            return;
        }
        self.delta.told.remove(key);
        self.kept.insert(key);
    }

    /// docs/spec/sync/peers.yaml, Verdict, Early, Signed; docs/spec/sync/keys.yaml, Slot
    pub(super) fn heard(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        (author, turn): (Author, u32),
        verdict: Verdict,
    ) {
        let Some(digest) = self.received(order, link, (author, turn), &verdict.units) else {
            return;
        };
        let said = statement(&digest, &verdict.units);
        if !self
            .members
            .key(author)
            .is_some_and(|key| seal::said_by(key, &said, &verdict.signature))
        {
            self.part(link);
            return;
        }
        let units = verdict.units.clone();
        self.deciding(order, Some(link), (author, turn), verdict);
        self.acknowledge(link, (author, turn), &units);
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn received(
        &mut self,
        order: &Order<'_, '_>,
        link: u32,
        (author, turn): (Author, u32),
        units: &[u32],
    ) -> Option<[u8; 32]> {
        if author == order.room.me() {
            return None;
        }
        if order.room.gone(author) {
            self.acknowledge(link, (author, turn), units);
            return None;
        }
        if let Some((header, _)) = order.room.header(author, turn) {
            return Some(header.digest);
        }
        if self.told(&(author, turn)).is_some() {
            self.told_by(order, link, (author, turn), units);
            self.acknowledge(link, (author, turn), units);
        } else if order.room.past(author, turn) {
            self.acknowledge(link, (author, turn), units);
        }
        None
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn acknowledge(&mut self, link: u32, (author, turn): (Author, u32), units: &[u32]) {
        self.send(
            link,
            Message::Holds {
                author,
                turn,
                units: units.to_vec(),
            },
        );
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn told_by(
        &mut self,
        order: &Order<'_, '_>,
        link: u32,
        key: (Author, u32),
        units: &[u32],
    ) {
        let far = self.stream.links.get(&link).map(|peer| peer.author);
        let Some(told) = self.delta.told.get_mut(&self.stream.told, &key) else {
            return;
        };
        if let Some(far) = far {
            told.hold(far, units);
        }
        self.retire(order, key);
    }

    /// docs/spec/sync/peers.yaml, Unsigned
    pub(super) fn unsigned(&mut self, order: &mut Order<'_, '_>) {
        let unsigned = order.room.unsigned();
        let Some(seed) = &self.stream.seed else {
            return;
        };
        for (key, units) in unsigned {
            self.sign(order, key, units, &mut |said| seed.said(said));
        }
    }

    /// docs/spec/sync/peers.yaml, Unsigned, Unmade
    pub fn settled(
        &mut self,
        order: &mut Order<'_, '_>,
        principal: Principal,
        units: &[u32],
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) {
        if let Some((header, _)) = order.room.principal(&principal.writer, principal.counter) {
            let key = (header.author, header.turn);
            order.room.unsign(key, units.to_vec());
            self.sign(order, key, units.to_vec(), sign);
        }
    }

    /// docs/spec/sync/peers.yaml, Withdrawn, Unproved
    pub fn refused(
        &mut self,
        order: &mut Order<'_, '_>,
        principal: Principal,
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) {
        let Some((header, _)) = order.room.principal(&principal.writer, principal.counter) else {
            return;
        };
        let units = order.room.units(header.author, header.turn);
        self.settled(order, principal, &units, sign);
    }

    /// docs/spec/sync/peers.yaml, Listed, Unsigned
    fn sign(
        &mut self,
        order: &mut Order<'_, '_>,
        key: (Author, u32),
        units: Vec<u32>,
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) {
        let Some((header, _)) = order.room.header(key.0, key.1) else {
            return;
        };
        let (digest, writer, counter) = (header.digest, header.writer, header.counter);
        if key.0 == order.room.me() {
            if !units.is_empty() {
                let signature = sign(&statement(&digest, &units));
                self.deciding(order, None, key, Verdict { units, signature });
            }
            order.room.answered(&writer, counter);
        }
        self.kept.insert(key);
    }

    fn deciding(
        &mut self,
        order: &mut Order<'_, '_>,
        from: Option<u32>,
        (author, turn): (Author, u32),
        verdict: Verdict,
    ) {
        let key = (author, turn);
        let units = verdict.units.clone();
        let mut told = self.told(&key).cloned();
        if order
            .room
            .adds(key, &units, told.as_ref().map(|told| &told.units))
        {
            let mut verdicts = self.rejection(order, key);
            verdicts.push(verdict.clone());
            let told = told.get_or_insert_default();
            told.units.extend(&units);
            order.room.withdraw(key, &told.units);
            self.delta.told.insert(key, told.clone());
            order.facts.keep(
                &Keep {
                    frames: vec![order.kept(key, verdicts)],
                    facts: Vec::new(),
                },
                order.room.me(),
            );
            self.broadcast(
                order.room,
                from,
                &Message::Rejected {
                    author,
                    turn,
                    verdict,
                },
            );
        }
        if let Some(from) = from {
            self.told_by(order, from, key, &units);
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn broadcast(&mut self, room: &Room, from: Option<u32>, message: &Message) {
        let stream = self.stream;
        for (&link, peer) in &stream.links {
            if Some(link) != from && !self.withholds(room, peer.author.account) {
                self.send(link, message.clone());
            }
        }
    }
}
