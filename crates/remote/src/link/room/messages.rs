//! docs/spec/sync/peers.yaml, Link, Forked, Released

use storage::room::{Keep, Motion, Order, Place, Room, Taken, Verdict};

use super::reading::{Draft, Effect};
use super::types::{Message, Principal, paired_statement, statement};
use super::{Author, BTreeMap, BTreeSet, Frame, Greeted, Header, Moved, Out, Stream};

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
                signature,
            } => self.heard(order, link, (author, turn), signature),
            Message::Paired {
                author,
                turn,
                pairs,
                signature,
            } => self.heard_pairs(order, link, (author, turn), pairs, signature),
            Message::Holds { author, turn } => self.told_by(order, link, author, turn),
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
                if proof.cut().is_some()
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

    /// docs/spec/sync/peers.yaml, Link, Released, Forked, Room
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
        for frame in lacked {
            self.cross(order, link, &frame);
        }
        self.verdicts(order, link);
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
            order.facts.keep(&Keep {
                frames: Vec::new(),
                facts: vec![order.proof_kept(author)],
            });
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

    /// docs/spec/sync/peers.yaml, Released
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

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn verdicts(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(far) = self.links.get(&link) else {
            return;
        };
        let owed: Vec<(Author, u32)> = self
            .told
            .iter()
            .filter(|((author, turn), told)| {
                self.vector(link, *author).is_some_and(|held| *turn < held)
                    && !told.contains(&far.author)
            })
            .map(|(key, _)| *key)
            .collect();
        for (author, turn) in owed {
            self.verdict(order, link, author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn verdict(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        if !self.told.contains_key(&(author, turn)) || !self.reaches(order.room, link) {
            return;
        }
        let message = match order.facts.verdict(author, turn) {
            Some(Verdict::Rejected(signature)) => Message::Rejected {
                author,
                turn,
                signature,
            },
            Some(Verdict::Paired(pairs, signature)) => Message::Paired {
                author,
                turn,
                pairs,
                signature,
            },
            None => return,
        };
        self.out.push(Out::Send {
            link,
            message: Box::new(message),
        });
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn verdicted(&self, order: &mut Order<'_, '_>, author: Author, turn: u32) {
        if self.told.contains_key(&(author, turn))
            && order.room.header(author, turn).is_some()
            && matches!(
                order.facts.verdict(author, turn),
                Some(Verdict::Rejected(_))
            )
        {
            order.room.reject(author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Released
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

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn retire(&mut self, order: &Order<'_, '_>, key: (Author, u32)) {
        let Some(told) = self.told.get(&key) else {
            return;
        };
        let me = order.room.me();
        let owed = self
            .members
            .authors()
            .any(|device| *device != me && *device != key.0 && !told.contains(device));
        if owed || order.room.header(key.0, key.1).is_some() {
            return;
        }
        self.told.remove(&key);
        self.kept.insert(key);
    }

    /// docs/spec/sync/peers.yaml, Released, Signed; docs/spec/sync/keys.yaml, Slot
    pub(super) fn heard(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        (author, turn): (Author, u32),
        signature: [u8; 64],
    ) {
        if author == order.room.me() {
            return;
        }
        let Some((header, _)) = order.room.header(author, turn) else {
            if self.told.contains_key(&(author, turn)) {
                self.told_by(order, link, author, turn);
                self.acknowledge(link, author, turn);
            } else if order.room.past(author, turn) {
                self.acknowledge(link, author, turn);
            } else {
                self.counts.dropped += 1;
            }
            return;
        };
        let said = statement(&header.digest);
        let vouched = self
            .members
            .devices(author.account)
            .any(|key| seal::said_by(key, &said, &signature));
        if !vouched {
            self.counts.forged += 1;
            self.part(link);
            return;
        }
        self.deciding(order, Some(link), (author, turn), signature);
        self.acknowledge(link, author, turn);
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/ids.md, Carried
    pub(super) fn heard_pairs(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        (author, turn): (Author, u32),
        pairs: Vec<Place>,
        signature: [u8; 64],
    ) {
        if author == order.room.me() {
            return;
        }
        let Some((header, _)) = order.room.header(author, turn) else {
            if self.told.contains_key(&(author, turn)) {
                self.told_by(order, link, author, turn);
                self.acknowledge(link, author, turn);
            } else if order.room.past(author, turn) {
                self.acknowledge(link, author, turn);
            } else {
                self.counts.dropped += 1;
            }
            return;
        };
        let said = paired_statement(&header.digest, &pairs);
        let vouched = self
            .members
            .devices(author.account)
            .any(|key| seal::said_by(key, &said, &signature));
        if !vouched {
            self.counts.forged += 1;
            self.part(link);
            return;
        }
        self.pairing(order, Some(link), (author, turn), pairs, signature);
        self.acknowledge(link, author, turn);
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn acknowledge(&mut self, link: u32, author: Author, turn: u32) {
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Holds { author, turn }),
        });
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released
    pub fn decide(
        &mut self,
        from: Option<u32>,
        author: Author,
        turn: u32,
        signature: [u8; 64],
    ) -> Result<bool, storage::StorageError> {
        Ok(self
            .lend(|stream, order| stream.deciding(order, from, (author, turn), signature))?
            .0)
    }
}

impl Draft<'_> {
    pub fn deciding(
        &mut self,
        order: &mut Order<'_, '_>,
        from: Option<u32>,
        (author, turn): (Author, u32),
        signature: [u8; 64],
    ) -> bool {
        if self.told.contains_key(&(author, turn)) || order.room.header(author, turn).is_none() {
            if let Some(from) = from {
                self.told_by(order, from, author, turn);
            }
            return false;
        }
        self.counts.verdicts += 1;
        self.told.insert((author, turn), BTreeSet::new());
        if let Some(from) = from {
            self.told_by(order, from, author, turn);
        }
        order.room.reject(author, turn);
        order.facts.keep(&Keep {
            frames: vec![order.kept((author, turn), Some(Verdict::Rejected(signature)))],
            facts: Vec::new(),
        });
        self.broadcast(
            order.room,
            from,
            &Message::Rejected {
                author,
                turn,
                signature,
            },
        );
        true
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/ids.md, Carried
    pub fn pairing(
        &mut self,
        order: &mut Order<'_, '_>,
        from: Option<u32>,
        (author, turn): (Author, u32),
        pairs: Vec<Place>,
        signature: [u8; 64],
    ) -> bool {
        if self.told.contains_key(&(author, turn)) || order.room.header(author, turn).is_none() {
            if let Some(from) = from {
                self.told_by(order, from, author, turn);
            }
            return false;
        }
        self.counts.verdicts += 1;
        self.told.insert((author, turn), BTreeSet::new());
        if let Some(from) = from {
            self.told_by(order, from, author, turn);
        }
        let maps: Vec<storage::RemoteIdMap> = pairs
            .iter()
            .map(|(table, minted, hosted)| storage::RemoteIdMap {
                table: table.clone(),
                server_document_id: hosted.clone(),
                local_document_id: minted.clone(),
            })
            .collect();
        let rows = order.filed(&maps);
        self.renamed.extend(rows);
        order.facts.keep(&Keep {
            frames: vec![order.kept(
                (author, turn),
                Some(Verdict::Paired(pairs.clone(), signature)),
            )],
            facts: Vec::new(),
        });
        self.broadcast(
            order.room,
            from,
            &Message::Paired {
                author,
                turn,
                pairs,
                signature,
            },
        );
        true
    }

    /// docs/spec/sync/peers.yaml, Released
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

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn told_by(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        let far = self.links.get(&link).map(|far| far.author);
        let Some(told) = self.told.get_mut(&(author, turn)) else {
            return;
        };
        if let Some(far) = far {
            told.insert(far);
        }
        self.retire(order, (author, turn));
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn rejections(&self) -> usize {
        self.told.len()
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/sync/keys.yaml, Slot
    pub fn rejected(
        &mut self,
        principal: Principal,
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) -> Result<Moved, storage::StorageError> {
        Ok(self
            .lend(|stream, order| {
                let Some((header, _)) = order.room.principal(&principal.writer, principal.counter)
                else {
                    return;
                };
                let (author, turn) = (header.author, header.turn);
                let signature = sign(&statement(&header.digest));
                stream.deciding(order, None, (author, turn), signature);
                order.room.answered(&principal.writer, principal.counter);
            })?
            .1)
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/storage/ids.md, Carried
    pub fn paired(
        &mut self,
        principal: Principal,
        mapped: &[Place],
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) -> Result<Moved, storage::StorageError> {
        Ok(self
            .lend(|stream, order| {
                let Some((header, _)) = order.room.principal(&principal.writer, principal.counter)
                else {
                    return;
                };
                let (author, turn, digest) = (header.author, header.turn, header.digest);
                let pairs = carried(order, (author, turn), mapped);
                if pairs.is_empty() {
                    return;
                }
                let signature = sign(&paired_statement(&digest, &pairs));
                stream.pairing(order, None, (author, turn), pairs, signature);
                order.room.answered(&principal.writer, principal.counter);
            })?
            .1)
    }
}

/// docs/spec/storage/ids.md, Carried
#[must_use]
pub fn carried(
    order: &Order<'_, '_>,
    (author, turn): (Author, u32),
    mapped: &[Place],
) -> Vec<Place> {
    let Some((_, _, Some(writes))) = order.room.held(author, turn) else {
        return Vec::new();
    };
    let mut inserted: BTreeSet<(String, String)> = BTreeSet::new();
    let mut named: BTreeSet<&str> = BTreeSet::new();
    for (op, write) in writes.iter().enumerate() {
        let op = u32::try_from(op).unwrap_or(u32::MAX);
        if let Motion::Arrive(_) = order.room.motion(author, turn, op)
            && let Some((table, row, _)) = order.facts.spell(write.unit())
        {
            inserted.insert((table, row));
        }
        if let Some(value) = order.room.value(author, turn, op) {
            value.held_minted(&mut |id| {
                named.insert(id);
            });
        }
    }
    let mut pairs: Vec<Place> = mapped
        .iter()
        .filter(|(table, minted, _)| {
            named.contains(minted.as_str()) && !inserted.contains(&(table.clone(), minted.clone()))
        })
        .cloned()
        .collect();
    pairs.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    pairs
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
        let Some((writes, motions)) = order.facts.keyed(&header, named) else {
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
            self.renamed.extend(rows);
        }
    }
}
