//! What a link says: hello, headers, proofs, verdicts and the decisions they reach.

use storage::room::{Keep, Order, Room};

use super::types::{Message, Principal, statement};
use super::{Author, BTreeMap, BTreeSet, Frame, Greeted, Header, Moved, Out, Stream, unpacked};

impl Stream {
    /// A message over `link`; a fork it proves sent round (docs/spec/sync/peers.yaml, Forked).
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

    /// A link's `hello`: the frames its vector shows it lacks, streamed, and the vector kept for its
    /// `Undecided` (docs/spec/sync/peers.yaml, Link, Released).
    ///
    /// docs/spec/sync/peers.yaml, Forked: where this end holds an author's turn the far end named,
    /// its chain there is compared with the far end's, and a difference answered with the headers
    /// this end holds of that chain up to the turn; a proof this end holds of an author the vector
    /// names is sent, once on the link.
    ///
    /// docs/spec/sync/peers.yaml, Room: the frames anchored past the log the far end holds are held
    /// back until its tips show that log reaching them, so the entries they stand on cross first
    /// and no honest frame waits there; none anchored on a root before the first it holds a log of
    /// crosses. A link to an account a delete or `Remove` this end holds removed is answered
    /// nothing: no frame, verdict, chain or proof.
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

    /// docs/spec/sync/peers.yaml, Forked: a link's chain exchange, each header verified under its
    /// author's key and checked against the frames this end holds; one that does not verify is
    /// forged and faults the link.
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

    /// docs/spec/sync/peers.yaml, Forked: the proof this end holds against `author`, sent on `link`
    /// unless a proof of that cut or a lower one went on it already, or its far end's account is
    /// one this end withholds from.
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

    /// docs/spec/sync/peers.yaml, Forked: each proof the room order took since this last ran, kept
    /// for the store and sent once on every link; the links of a device it convicts, other than
    /// this end's own, then refused, the proof against it sent first, so it is no member here,
    /// Fingers routes around it, and it holds the proof against itself.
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

    /// docs/spec/sync/peers.yaml, Released: a link's `Undecided`, the records its far end shows,
    /// answered with the verdict this end holds of each, one page at most.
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

    /// docs/spec/sync/peers.yaml, Released: each verdict this end holds of a frame `link`'s far end
    /// holds that its device has not acknowledged, sent, so a member away while it went round holds
    /// it at its next link and the verdict can retire once it says so.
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

    /// The verdict of `author`'s frame at `turn` sent on `link`; its far end's device counts told
    /// only once it says it holds it ([`Message::Holds`]), for a send may never arrive.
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

    /// `link`'s far end holds `author`'s frame at `turn`: it sent it, asked of it, or was sent it.
    pub(super) fn held_by(&mut self, link: u32, author: Author, turn: u32) {
        if let Some(far) = self.links.get_mut(&link) {
            let held = far.vector.entry(author).or_default();
            *held = (*held).max(turn.saturating_add(1));
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a frame taken of which this end holds a verdict,
    /// pruned since or taken again, is decided by it again.
    pub(super) fn verdicted(&self, order: &mut Order<'_, '_>, author: Author, turn: u32) {
        if self.told.contains_key(&(author, turn)) && order.room.header(author, turn).is_some() {
            order.room.reject(author, turn);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: a foreign frame placed here asked of every other link
    /// whose far end holds it, so a verdict that went round before this end held the frame comes
    /// now.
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

    /// docs/spec/sync/peers.yaml, Released: a verdict whose frame this end let go retires once
    /// every device the logs seat, its frame's author and this end aside, was told it.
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

    /// docs/spec/sync/peers.yaml, Released: the verdicts this end holds, of frames it holds and of
    /// frames pruned while a seated device may not hold them.
    #[must_use]
    pub fn rejections(&self) -> usize {
        self.told.len()
    }

    /// docs/spec/sync/peers.yaml, Released, Signed: a `rejected` a link brought, taken only as its
    /// author's account's: signed, of the frame this end holds, by a device key the room's logs
    /// seat under the author's account, the author's own or, for a restored device's
    /// predecessor, its successor's (docs/spec/sync/keys.yaml, Slot); one of a frame this end
    /// does not hold is dropped, and one of this device's own records is not taken, for its own
    /// deployment's answer alone decides it. A signature that does not verify is forged and
    /// faults the link. A verdict this end then holds, or of a frame it let go and takes no more,
    /// is acknowledged on the link that brought it.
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

    /// docs/spec/sync/peers.yaml, Released: the verdict of `author`'s frame at `turn` that `link`
    /// brought is held here, said back to its far end.
    pub(super) fn acknowledge(&mut self, link: u32, author: Author, turn: u32) {
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Holds { author, turn }),
        });
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s `rejected` of its frame at `turn`, which this
    /// end holds (with its body, its header alone, or waiting on its anchor), signed by its device
    /// key: its writes leave every cell, so a decided frame never places again, offline or online;
    /// the verdict is kept beside the frame in the store, and goes round once, to every link but
    /// `from` this end does not withhold from, each far device counted told when it says it holds
    /// it. Whether it was new here.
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

    /// `link`'s far end sent the verdict of `author`'s frame at `turn`, or said it holds it: its
    /// device holds it.
    pub(super) fn told_by(&mut self, order: &Order<'_, '_>, link: u32, author: Author, turn: u32) {
        let Some(told) = self.told.get_mut(&(author, turn)) else {
            return;
        };
        if let Some(far) = self.links.get(&link) {
            told.insert(far.author);
        }
        self.retire(order, (author, turn));
    }

    /// docs/spec/sync/peers.yaml, Released: this device's deployment answered its own record
    /// `principal` rejected. The frame of it this end holds, which this device or its predecessor
    /// wrote under its account (docs/spec/sync/keys.yaml, Slot), is decided, the device key
    /// signing the verdict that goes round.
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

    /// A frame a link sent by its writes' names: keyed by this end's cells and taken.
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
