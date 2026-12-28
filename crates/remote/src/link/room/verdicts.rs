//! docs/spec/sync/peers.yaml, Verdict, Kept, Sent, Unsigned

use std::collections::{BTreeMap, BTreeSet};

use storage::room::{Keep, Order, Room};

use super::draft::Draft;
use super::message::Message;
use super::types::{Principal, statement};
use super::{Author, FrameId, Record, Verdict};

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
    pub(super) fn told(&self, key: &FrameId) -> Option<&Rejection> {
        self.delta.told.get(&self.stream.told, key)
    }

    fn told_keys(&self) -> Vec<FrameId> {
        self.delta
            .told
            .iter(&self.stream.told)
            .map(|(key, _)| *key)
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub(super) fn rejection(&self, order: &Order<'_, '_>, key: FrameId) -> Vec<Verdict> {
        if self.told(&key).is_some() {
            order.facts.verdicts(key.author, key.turn)
        } else {
            Vec::new()
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn verdicts(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(far) = self.stream.links.get(&link).map(|peer| peer.author) else {
            return;
        };
        let owed: Vec<FrameId> = self
            .delta
            .told
            .iter(&self.stream.told)
            .filter(|(id, told)| {
                self.vector(link, id.author)
                    .is_some_and(|held| id.turn < held)
                    && !told.held(far)
            })
            .map(|(key, _)| *key)
            .collect();
        for id in owed {
            self.verdict(order, link, id.author, id.turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub(super) fn verdict(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        if self.told(&FrameId::new(author, turn)).is_none() || !self.reaches(order.room, link) {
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
        let id = FrameId::new(author, turn);
        if let Some(told) = self.told(&id) {
            order.room.withdraw(id, &told.units);
        }
    }

    pub(super) fn retire_all(&mut self, order: &Order<'_, '_>) {
        for key in self.told_keys() {
            self.retire(order, key);
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn retire(&mut self, order: &Order<'_, '_>, key: FrameId) {
        let Some(told) = self.told(&key) else {
            return;
        };
        let me = order.room.me();
        let owed = self
            .members
            .authors()
            .any(|device| *device != me && *device != key.author && !told.held(*device));
        if owed || order.room.header(key.author, key.turn).is_some() {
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
        id: FrameId,
        verdict: Verdict,
    ) {
        let Some(digest) = self.received(order, link, id, &verdict.units) else {
            return;
        };
        let said = statement(&digest, &verdict.units);
        if !self
            .members
            .key(id.author)
            .is_some_and(|key| seal::said_by(key, &said, &verdict.signature))
        {
            self.part(link);
            return;
        }
        let units = verdict.units.clone();
        self.deciding(order, Some(link), id, verdict);
        self.acknowledge(link, id, &units);
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn received(
        &mut self,
        order: &Order<'_, '_>,
        link: u32,
        id: FrameId,
        units: &[u32],
    ) -> Option<[u8; 32]> {
        if id.author == order.room.me() {
            return None;
        }
        if order.room.gone(id.author) {
            self.acknowledge(link, id, units);
            return None;
        }
        if let Some((header, _)) = order.room.header(id.author, id.turn) {
            return Some(header.digest);
        }
        if self.told(&id).is_some() {
            self.told_by(order, link, id, units);
            self.acknowledge(link, id, units);
        } else if order.room.past(id.author, id.turn) {
            self.acknowledge(link, id, units);
        }
        None
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn acknowledge(&mut self, link: u32, FrameId { author, turn }: FrameId, units: &[u32]) {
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
        key: FrameId,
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
        if let Some((header, _)) = order.room.principal(principal.record()) {
            let key = FrameId::new(header.author, header.turn);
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
        let Some((header, _)) = order.room.principal(principal.record()) else {
            return;
        };
        let units = order.room.units(header.author, header.turn);
        self.settled(order, principal, &units, sign);
    }

    /// docs/spec/sync/peers.yaml, Listed, Unsigned
    fn sign(
        &mut self,
        order: &mut Order<'_, '_>,
        key: FrameId,
        units: Vec<u32>,
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) {
        let Some((header, _)) = order.room.header(key.author, key.turn) else {
            return;
        };
        let record = Record {
            writer: sequence::Writer(header.writer),
            counter: header.counter,
        };
        let digest = header.digest;
        if key.author == order.room.me() {
            if !units.is_empty() {
                let signature = sign(&statement(&digest, &units));
                self.deciding(order, None, key, Verdict { units, signature });
            }
            order.room.answered(record);
        }
        self.kept.insert(key);
    }

    fn deciding(
        &mut self,
        order: &mut Order<'_, '_>,
        from: Option<u32>,
        key: FrameId,
        verdict: Verdict,
    ) {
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
                    author: key.author,
                    turn: key.turn,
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
