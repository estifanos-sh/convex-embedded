//! docs/spec/sync/peers.yaml, Link, Forked, Released

use storage::room::{Keep, Order, Room};

use super::types::{Message, Principal, statement};
use super::{Author, BTreeMap, BTreeSet, Frame, Greeted, Header, Moved, Out, Stream, unpacked};

impl Stream {
    /// docs/spec/sync/peers.yaml, Forked
    pub fn received(&mut self, link: u32, message: Message) -> Moved {
        if !self.links.contains_key(&link) {
            return Moved::default();
        }
        self.lend(|stream, order| {
            stream.message(order, link, message);
            stream.proving(order);
        })
        .1
    }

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
            Message::Holds { author, turn } => self.told_by(order, link, author, turn),
            Message::Lane { up } => self.laned(link, up),
            Message::Carried { replica, push } => self.handed(replica, *push),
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
            Message::Keys { records } => self.brought(link, records),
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
                    if let Some(moved) = self.routes.heard(link, head) {
                        self.out.push(Out::Send {
                            link: moved.link,
                            message: Box::new(Message::Take {
                                author: unpacked(moved.author),
                                from: moved.from,
                            }),
                        });
                    }
                }
                self.out.push(Out::Send {
                    link,
                    message: Box::new(Message::Acked),
                });
            }
            Message::Acked => {
                if let Some(heads) = self.heads.acked(link) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Heads { heads }),
                    });
                }
            }
            Message::Take { author, from } => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.takes.insert(author);
                }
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
        if self
            .links
            .get(&link)
            .is_some_and(|far| matches!(far.greeted, Greeted::Held { .. }))
        {
            self.part(link);
            return;
        }
        if let Some(far) = self.links.get_mut(&link) {
            far.greeted = Greeted::Held { log, first };
        }
        if !self.reaches(order.room, link) {
            return;
        }
        let held: BTreeMap<Author, u32> = vector
            .iter()
            .map(|(author, turn, _)| (*author, *turn))
            .collect();
        if let Some(far) = self.links.get_mut(&link) {
            far.ahead.clear();
        }
        let lacked = order.room.lacks(&held);
        if let Some(far) = self.links.get_mut(&link) {
            far.vector = held;
        }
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
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        if far.proved.get(&author).is_some_and(|sent| *sent <= cut) {
            return;
        }
        far.proved.insert(author, cut);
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
                    self.links.remove(&link);
                    self.heads.closed(link);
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
                far.vector.get(author).is_some_and(|held| turn < held)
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
        let Some(signature) = order.facts.verdict(author, turn) else {
            return;
        };
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Rejected {
                author,
                turn,
                signature,
            }),
        });
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn held_by(&mut self, link: u32, author: Author, turn: u32) {
        if let Some(far) = self.links.get_mut(&link) {
            let held = far.vector.entry(author).or_default();
            *held = (*held).max(turn.saturating_add(1));
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn verdicted(&self, order: &mut Order<'_, '_>, author: Author, turn: u32) {
        if self.told.contains_key(&(author, turn)) && order.room.header(author, turn).is_some() {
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
                    && far.vector.get(&author).is_some_and(|held| turn < *held)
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

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn rejections(&self) -> usize {
        self.told.len()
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

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn acknowledge(&mut self, link: u32, author: Author, turn: u32) {
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Holds { author, turn }),
        });
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn decide(
        &mut self,
        from: Option<u32>,
        author: Author,
        turn: u32,
        signature: [u8; 64],
    ) -> bool {
        self.lend(|stream, order| stream.deciding(order, from, (author, turn), signature))
            .0
            .unwrap_or_default()
    }

    pub(super) fn deciding(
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
            frames: vec![order.kept((author, turn), Some(signature))],
            facts: Vec::new(),
        });
        let message = Message::Rejected {
            author,
            turn,
            signature,
        };
        let links: Vec<u32> = self
            .links
            .iter()
            .filter(|(link, far)| {
                Some(**link) != from && !self.withholds(order.room, far.author.account)
            })
            .map(|(link, _)| *link)
            .collect();
        for link in links {
            self.out.push(Out::Send {
                link,
                message: Box::new(message.clone()),
            });
        }
        true
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(super) fn told_by(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        let Some(told) = self.told.get_mut(&(author, turn)) else {
            return;
        };
        if let Some(far) = self.links.get(&link) {
            told.insert(far.author);
        }
        self.retire(order, (author, turn));
    }

    /// docs/spec/sync/peers.yaml, Released; docs/spec/sync/keys.yaml, Slot
    pub fn rejected(
        &mut self,
        principal: Principal,
        sign: &mut dyn FnMut(&[u8]) -> [u8; 64],
    ) -> Moved {
        self.lend(|stream, order| {
            let Some((header, _)) = order.room.principal(&principal.writer, principal.counter)
            else {
                return;
            };
            let (author, turn) = (header.author, header.turn);
            let signature = sign(&statement(&header.digest));
            stream.deciding(order, None, (author, turn), signature);
            order.room.answered(&principal.writer, principal.counter);
        })
        .1
    }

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
        self.taking(order, Some(link), &frame);
    }
}
