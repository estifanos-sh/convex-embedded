//! docs/spec/sync/peers.yaml, Link, Room, Sent, Forked

use std::collections::BTreeMap;

use storage::room::{Keep, Order};

use super::draft::Draft;
use super::message::Message;
use super::peer::Greeted;
use super::{Author, FrameId, Header, Out, Proof};

impl Draft<'_> {
    pub(super) fn message(&mut self, order: &mut Order<'_, '_>, link: u32, message: Message) {
        match message {
            Message::Hello { vector, log, first } => self.hello(order, link, vector, log, first),
            Message::Delete { deletion } => self.deleting(order, &deletion),
            Message::Frame {
                header,
                signature,
                writes,
            } => match writes {
                Some(named) => self.named(order, link, header, signature, &named),
                None => self.headed(order, &header, signature),
            },
            Message::Heads { heads } => {
                for head in heads {
                    self.heard_head(link, head);
                }
                self.send(link, Message::Acked);
            }
            Message::Acked => self.acked(link),
            Message::Take { author, from } => {
                self.take_from(link, author);
                for frame in order.room.chain(author, from) {
                    self.cross(order, link, &frame);
                }
            }
            Message::Proof { proof } => self.proof(order, link, *proof),
            Message::Chain { headers } => self.compare(order, link, headers),
            Message::Tips { tips, reply } => self.told_tips(order, link, tips, reply),
            Message::Keys { records } => self.brought(link, records),
            Message::Undecided { records } => self.undecided(order, link, records),
            Message::Rejected {
                author,
                turn,
                verdict,
            } => self.heard(order, link, FrameId::new(author, turn), verdict),
            Message::Holds {
                author,
                turn,
                units,
            } => self.told_by(order, link, FrameId::new(author, turn), &units),
            Message::Lane { up } => self.laned(link, up),
            Message::Carried { replica, push } => self.delta.carried.push((replica, *push)),
        }
    }

    /// docs/spec/sync/peers.yaml, Link, Room, Sent
    pub(super) fn linking(&mut self, order: &Order<'_, '_>, link: u32) {
        let Some(author) = self
            .stream
            .links
            .get(&link)
            .map(|peer| peer.author)
            .filter(|author| !order.room.convicts(*author))
        else {
            self.delta.out.push(Out::Refuse { link });
            self.end(link);
            return;
        };
        self.superseded(author);
        self.greeted_as(link, Greeted::Awaited);
        if self.withholds(order.room, author.account) {
            return;
        }
        let vector = order
            .room
            .vector()
            .into_iter()
            .map(|(author, turn)| {
                let chain = order.room.chained(author, turn).unwrap_or_default();
                (author, turn, chain)
            })
            .collect();
        self.send(
            link,
            Message::Hello {
                vector,
                log: (order.room.successions(), order.room.length()),
                first: order.room.first(),
            },
        );
        for deletion in self.deletions(order.room) {
            self.send(link, Message::Delete { deletion });
        }
        let me = order.room.me();
        let shown: Vec<FrameId> = order.room.shown().filter(|id| id.author != me).collect();
        for page in shown.chunks(value::Limits::ARRAY_ITEMS) {
            self.send(
                link,
                Message::Undecided {
                    records: page.to_vec(),
                },
            );
        }
        self.tell_in(order.room, link, false);
        if self.stream.custody.up() {
            self.send(link, Message::Lane { up: true });
        }
    }

    /// docs/spec/sync/peers.yaml, Link, Sent, Forked, Room
    fn hello(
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
        self.greeted_as(link, Greeted::Held { log, first });
        if !self.reaches(order.room, link) {
            return;
        }
        let held: BTreeMap<Author, u32> = vector
            .iter()
            .map(|(author, turn, _)| (*author, *turn))
            .collect();
        let lacked = order.room.lacks(&held);
        self.replace_vector(link, &held);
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
                    self.send(
                        link,
                        Message::Chain {
                            headers: page.to_vec(),
                        },
                    );
                }
            }
            self.prove(order, link, author);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    fn compare(&mut self, order: &mut Order<'_, '_>, link: u32, headers: Vec<(Header, [u8; 64])>) {
        for (header, signature) in headers {
            if order.room.gone(header.author) {
                continue;
            }
            if !self.signed(&header, &signature) {
                self.part(link);
                return;
            }
            order.room.check(&header, signature);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked, Signed
    fn proof(&mut self, order: &mut Order<'_, '_>, link: u32, proof: Proof) {
        let (first, second) = (&proof.first, &proof.second);
        if order.room.gone(first.0.author) {
            return;
        }
        if proof.cut().is_some()
            && self.signed(&first.0, &first.1)
            && self.signed(&second.0, &second.1)
        {
            order.room.prove(proof);
        } else {
            self.part(link);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    fn prove(&mut self, order: &Order<'_, '_>, link: u32, author: Author) {
        if self.members.key(author).is_none() || !self.reaches(order.room, link) {
            return;
        }
        let Some(proof) = order.room.proof(author) else {
            return;
        };
        let Some(FrameId { turn: cut, .. }) = proof.cut() else {
            return;
        };
        if self.proved(link, author).is_some_and(|sent| sent <= cut) {
            return;
        }
        self.proof_sent(link, author, cut);
        self.send(
            link,
            Message::Proof {
                proof: Box::new(proof.clone()),
            },
        );
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn proving(&mut self, order: &mut Order<'_, '_>) {
        let stream = self.stream;
        for author in order.room.proved() {
            order.facts.keep(
                &Keep {
                    frames: Vec::new(),
                    facts: vec![order.proof_kept(author)],
                },
                order.room.me(),
            );
            for (&link, peer) in &stream.links {
                let convicted = author != order.room.me() && peer.author == author;
                self.prove(order, link, author);
                if convicted {
                    self.end(link);
                    self.delta.out.push(Out::Refuse { link });
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    fn undecided(&mut self, order: &Order<'_, '_>, link: u32, mut records: Vec<FrameId>) {
        records.truncate(value::Limits::ARRAY_ITEMS);
        for record in records {
            let FrameId { author, turn } = record;
            self.held_by(link, author, turn);
            self.verdict(order, link, author, turn);
        }
    }
}
