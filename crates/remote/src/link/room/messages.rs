//! docs/spec/sync/peers.yaml, Link, Forked, Verdict, Kept, Sent

use storage::room::{Departed, Keep, Order, Room, Taken, Verdict};

use super::reading::{Draft, Effect};
use super::types::{Message, Principal, statement};
use super::{Author, BTreeMap, Frame, Greeted, Header, Moved, Out, Stream};

impl Stream {
    /// docs/spec/sync/peers.yaml, Forked
    pub fn received(
        &mut self,
        link: u32,
        message: Message,
    ) -> Result<Moved, storage::StorageError> {
        if !self.links.contains_key(&link) {
            return Ok(Moved::default());
        }
        Ok(self
            .lend(|stream, order| {
                stream.message(order, link, message);
                stream.proving(order);
            })?
            .1)
    }
}

impl Draft<'_> {
    pub(super) fn message(&mut self, order: &mut Order<'_, '_>, link: u32, message: Message) {
        match message {
            Message::Hello { vector, log, first } => self.hello(order, link, vector, log, first),
            Message::Chain { headers } => self.compare(order, link, headers),
            Message::Undecided { records } => self.undecided(order, link, records),
            Message::Rejected {
                author,
                turn,
                verdict,
            } => self.heard(order, link, (author, turn), verdict),
            Message::Holds {
                author,
                turn,
                units,
            } => self.told_by(order, link, (author, turn), &units),
            Message::Lane { up } => self.out.edit(Effect::Lane(link, up)),
            Message::Carried { replica, push } => self.out.edit(Effect::Handed(replica, push)),
            Message::Delete { deletion } => {
                if !self.deleting(order, &deletion) {
                    self.counts.refused += 1;
                }
            }
            Message::Frame {
                header,
                signature,
                writes,
            } => match writes {
                Some(named) => self.named(order, link, header, signature, &named),
                None => self.headed(order, &header, signature),
            },
            Message::Tips { tips, reply } => self.told(order, link, tips, reply),
            Message::Keys { records } => self.out.edit(Effect::Brought(link, records)),
            Message::Proof { proof } => {
                let (first, second) = (&proof.first, &proof.second);
                if order.room.gone(first.0.author) {
                    self.counts.dropped += 1;
                } else if proof.cut().is_some()
                    && self.signed(&first.0, &first.1)
                    && self.signed(&second.0, &second.1)
                {
                    if order.room.prove(*proof) {
                        self.counts.proofs += 1;
                    }
                } else {
                    self.counts.forged += 1;
                    self.part(link);
                }
            }
            Message::Heads { heads } => {
                for head in heads {
                    self.out.edit(Effect::Heard(link, head));
                }
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Acked),
                });
            }
            Message::Acked => {
                self.out.edit(Effect::Acked(link));
            }
            Message::Take { author, from } => {
                self.taking_from(link, author);
                for frame in order.room.chain(author, from) {
                    self.cross(order, link, &frame);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Link, Sent, Forked, Room
    pub(super) fn hello(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        vector: Vec<(Author, u32, [u8; 32])>,
        log: (u32, u32),
        first: u32,
    ) {
        if matches!(self.greeted(link), Some(Greeted::Held { .. })) {
            self.part(link);
            return;
        }
        self.greeting(link, Greeted::Held { log, first });
        if !self.reaches(order.room, link) {
            return;
        }
        let held: BTreeMap<Author, u32> = vector
            .iter()
            .map(|(author, turn, _)| (*author, *turn))
            .collect();
        let lacked = order.room.lacks(&held);
        self.greeted_vector(link, held);
        self.verdicts(order, link);
        for frame in lacked {
            self.cross(order, link, &frame);
        }
        for (author, turn, chain) in vector {
            if order
                .room
                .chained(author, turn)
                .is_some_and(|held| held != chain)
            {
                let headers = order.room.headers(author, turn);
                for page in headers.chunks(value::Limits::ARRAY_ITEMS) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Chain {
                            headers: page.to_vec(),
                        }),
                    });
                }
            }
            self.prove(order, link, author);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn compare(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        headers: Vec<(Header, [u8; 64])>,
    ) {
        for (header, signature) in headers {
            if order.room.gone(header.author) {
                self.counts.dropped += 1;
                continue;
            }
            if !self.signed(&header, &signature) {
                self.counts.forged += 1;
                self.part(link);
                return;
            }
            if order.room.check(&header, signature) {
                self.counts.proofs += 1;
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn prove(&mut self, order: &Order<'_, '_>, link: u32, author: Author) {
        if self.members.key(author).is_none() || !self.reaches(order.room, link) {
            return;
        }
        let Some(proof) = order.room.proof(author) else {
            return;
        };
        let Some((_, cut)) = proof.cut() else {
            return;
        };
        if !self.connected(link) {
            return;
        }
        if self.proved(link, author).is_some_and(|sent| sent <= cut) {
            return;
        }
        self.proof(link, author, cut);
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Proof {
                proof: Box::new(proof.clone()),
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn proving(&mut self, order: &mut Order<'_, '_>) {
        let proved = order.room.proved();
        for author in proved {
            order.facts.keep(
                &Keep {
                    frames: Vec::new(),
                    facts: vec![order.proof_kept(author)],
                },
                order.room.me(),
            );
            let links: Vec<u32> = self.links.keys().copied().collect();
            for link in links {
                let convicted = author != order.room.me()
                    && self
                        .links
                        .get(&link)
                        .is_some_and(|far| far.author == author);
                self.prove(order, link, author);
                if convicted {
                    self.unlinked(link);
                    self.out.push(Out::Refuse { link });
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn undecided(
        &mut self,
        order: &Order<'_, '_>,
        link: u32,
        mut records: Vec<(Author, u32)>,
    ) {
        if !self.links.contains_key(&link) {
            return;
        }
        records.truncate(value::Limits::ARRAY_ITEMS);
        for (author, turn) in records {
            self.held_by(link, author, turn);
            if self.told.contains_key(&(author, turn)) {
                self.counts.answered += 1;
                self.verdict(order, link, author, turn);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn verdicts(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(far) = self.links.get(&link) else {
            return;
        };
        let owed: Vec<(Author, u32)> = self
            .told
            .iter()
            .filter(|((author, turn), told)| {
                self.vector(link, *author).is_some_and(|held| *turn < held)
                    && !told.held(far.author)
            })
            .map(|(key, _)| *key)
            .collect();
        for (author, turn) in owed {
            self.verdict(order, link, author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub(super) fn verdict(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        if !self.told.contains_key(&(author, turn)) || !self.reaches(order.room, link) {
            return;
        }
        for verdict in order.facts.verdicts(author, turn) {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Rejected {
                    author,
                    turn,
                    verdict,
                }),
            });
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn verdicted(&self, order: &mut Order<'_, '_>, author: Author, turn: u32) {
        if let Some(told) = self.told.get(&(author, turn)) {
            order.room.withdraw((author, turn), &told.units);
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    pub(super) fn ask(&mut self, room: &Room, from: Option<u32>, author: Author, turn: u32) {
        if author == room.me() {
            return;
        }
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(link, far)| {
                Some(**link) != from
                    && !self.withholds(room, far.author.account)
                    && self.connected(**link)
                    && self.vector(**link, author).is_some_and(|held| turn < held)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(Message::Undecided {
                    records: vec![(author, turn)],
                }),
            });
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn retire(&mut self, order: &Order<'_, '_>, key: (Author, u32)) {
        let Some(told) = self.told.get(&key) else {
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
        self.told.remove(&key);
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
        if !self.vouched(link, author, &said, &verdict.signature) {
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
        let Some((header, _)) = order.room.header(author, turn) else {
            if self.told.contains_key(&(author, turn)) {
                self.told_by(order, link, (author, turn), units);
                self.acknowledge(link, (author, turn), units);
            } else if order.room.past(author, turn) {
                self.acknowledge(link, (author, turn), units);
            } else {
                self.counts.dropped += 1;
            }
            return None;
        };
        Some(header.digest)
    }

    /// docs/spec/sync/peers.yaml, Signed
    fn vouched(&mut self, link: u32, author: Author, said: &[u8], signature: &[u8; 64]) -> bool {
        let vouched = self
            .members
            .key(author)
            .is_some_and(|key| seal::said_by(key, said, signature));
        if !vouched {
            self.counts.forged += 1;
            self.part(link);
        }
        vouched
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn acknowledge(&mut self, link: u32, (author, turn): (Author, u32), units: &[u32]) {
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Holds {
                author,
                turn,
                units: units.to_vec(),
            }),
        });
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room, Forked
    pub(super) fn depart(&self, order: &mut Order<'_, '_>) {
        for author in self.members.removed() {
            order.room.remove(Departed::Device(*author));
        }
    }

    /// docs/spec/sync/peers.yaml, Unsigned
    pub(super) fn unsigned(&mut self, order: &mut Order<'_, '_>) {
        let unsigned = order.room.unsigned();
        let Some(seed) = (!unsigned.is_empty())
            .then(|| seal::Seed::take(self.secret.to_vec()))
            .flatten()
        else {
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
        let mut told = self.told.get(&key).cloned();
        if order
            .room
            .adds(key, &units, told.as_ref().map(|told| &told.units))
        {
            let mut verdicts = self.rejection(order, key);
            verdicts.push(verdict.clone());
            let told = told.get_or_insert_default();
            told.units.extend(&units);
            self.counts.verdicts += 1;
            order.room.withdraw(key, &told.units);
            self.told.insert(key, told.clone());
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
    fn broadcast(&mut self, room: &Room, from: Option<u32>, message: &Message) {
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(link, far)| Some(**link) != from && !self.withholds(room, far.author.account))
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(message.clone()),
            });
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    fn told_by(&mut self, order: &Order<'_, '_>, link: u32, key: (Author, u32), units: &[u32]) {
        let far = self.links.get(&link).map(|far| far.author);
        let Some(told) = self.told.get_mut(&key) else {
            return;
        };
        if let Some(far) = far {
            told.hold(far, units);
        }
        self.retire(order, key);
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Kept
    #[must_use]
    pub fn rejections(&self) -> usize {
        self.told.len()
    }
}

impl Draft<'_> {
    /// docs/spec/sync/link.yaml, Framed
    pub(super) fn named(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        header: Header,
        signature: [u8; 64],
        named: &[super::Named],
    ) {
        let values = named.iter().map(|write| write.value.clone()).collect();
        let Some((writes, motions)) = order.facts.keyed(named) else {
            return;
        };
        let frame = Frame {
            header,
            signature,
            writes,
            motions,
            values,
        };
        if matches!(
            self.taking(order, Some(link), &frame),
            Taken::Placed | Taken::Waits
        ) {
            let rows = order.sourced(&frame.header.reference());
            self.renamed.join(rows);
        }
    }
}
