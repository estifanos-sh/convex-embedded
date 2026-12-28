//! docs/spec/sync/peers.yaml, Room, Forked, Fingers

use storage::room::{Effect, Frame, Order, Taken};
use value::Digest;

use super::draft::Draft;
use super::message::{Message, body, header_bytes};
use super::peer::Greeted;
use super::types::{Claim, Principal};
use super::{Author, FrameId, Header, Motion, Named, Out, digest};
use crate::link::fingers::Head;

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn cross(&mut self, order: &mut Order<'_, '_>, link: u32, frame: &Frame) {
        if !self.connected(link) {
            return;
        }
        let Some(account) = self.stream.links.get(&link).map(|peer| peer.author.account) else {
            return;
        };
        if self.withholds(order.room, account) {
            return;
        }
        let Some(greeted) = self.greeted(link) else {
            return;
        };
        let header = &frame.header;
        let anchor = (header.era.successions, header.anchor);
        let log = match greeted {
            Greeted::Held { first, .. } if header.era.successions < first => return,
            Greeted::Held { log, .. } => Some(log),
            Greeted::Unopened | Greeted::Awaited => None,
        };
        if log.is_none_or(|log| anchor > log) {
            self.hold_back(link, (anchor.0, anchor.1, header.author, header.turn));
            return;
        }
        self.held_by(link, header.author, header.turn);
        // docs/spec/storage/durability.md, Marker
        if order.room.send(header.author, header.turn) {
            self.delta.out.push(Out::Fence);
        }
        let writes = order
            .room
            .bodied(header.author, header.turn)
            .then(|| order.spoken(header, &frame.writes));
        self.send(
            link,
            Message::Frame {
                header: header.clone(),
                signature: frame.signature,
                writes,
            },
        );
        self.verdict(order, link, header.author, header.turn);
    }

    /// docs/spec/sync/peers.yaml, Room, Fingers
    pub(super) fn release(&mut self, order: &mut Order<'_, '_>, link: u32) {
        let Some(Greeted::Held {
            log: (successions, length),
            ..
        }) = self.greeted(link)
        else {
            return;
        };
        let end = (successions, length.saturating_add(1), Author::default(), 0);
        for (_, _, author, turn) in self.reached(link, end) {
            if let Some(frame) = order.room.frame(author, turn) {
                self.cross(order, link, &frame);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Sent
    fn ask(&mut self, order: &Order<'_, '_>, from: Option<u32>, author: Author, turn: u32) {
        if author == order.room.me() {
            return;
        }
        let stream = self.stream;
        for (&link, peer) in &stream.links {
            if Some(link) != from
                && !self.withholds(order.room, peer.author.account)
                && self.connected(link)
                && self.vector(link, author).is_some_and(|held| turn < held)
            {
                self.send(
                    link,
                    Message::Undecided {
                        records: vec![FrameId::new(author, turn)],
                    },
                );
            }
        }
    }

    fn taking(&mut self, order: &mut Order<'_, '_>, link: u32, frame: &Frame) -> Taken {
        let lying = self.lying(&frame.header);
        let taken = order.room.take(frame, &mut &order.facts, lying);
        let header = &frame.header;
        self.held_by(link, header.author, header.turn);
        self.verdicted(order, header.author, header.turn);
        if taken == Taken::Placed
            && self
                .told(&FrameId::new(header.author, header.turn))
                .is_none()
            && order.room.live(header.author, header.turn)
        {
            self.ask(order, Some(link), header.author, header.turn);
        }
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed | Taken::Split => return taken,
            Taken::Convicted => {
                self.kept.insert(FrameId::new(header.author, header.turn));
                return taken;
            }
        }
        if !order.room.relays(header) {
            return taken;
        }
        self.placed_from(header.author, header.turn, link);
        let author = header.author.packed();
        let stream = self.stream;
        for (&other, peer) in &stream.links {
            if other == link || self.withholds(order.room, peer.author.account) {
                continue;
            }
            if self.takes(other, header.author) {
                self.cross(order, other, frame);
            } else {
                self.durable(
                    other,
                    Head {
                        author,
                        turn: header.turn,
                    },
                );
            }
        }
        taken
    }

    /// docs/spec/sync/peers.yaml, Projected, Forked
    pub(super) fn headed(
        &mut self,
        order: &mut Order<'_, '_>,
        header: &Header,
        signature: [u8; 64],
    ) {
        let lying = self.lying(header);
        let taken = order.room.take_header(header, signature, lying);
        self.verdicted(order, header.author, header.turn);
        if matches!(taken, Taken::Headed | Taken::Convicted) {
            self.kept.insert(FrameId::new(header.author, header.turn));
        }
        if taken != Taken::Headed || !order.room.relays(header) {
            return;
        }
        let frame = Frame {
            header: header.clone(),
            signature,
            writes: Vec::new(),
            motions: Vec::new(),
            values: Vec::new(),
        };
        let stream = self.stream;
        for &link in stream.links.keys() {
            if self.takes(link, header.author) {
                self.cross(order, link, &frame);
            }
        }
    }

    /// docs/spec/sync/link.yaml, Framed
    pub(super) fn named(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        header: Header,
        signature: [u8; 64],
        named: &[Named],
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
            self.taking(order, link, &frame),
            Taken::Placed | Taken::Waits
        ) {
            let rows = order.sourced(&frame.header.reference());
            self.renamed.join(rows);
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claiming(
        &mut self,
        order: &mut Order<'_, '_>,
        named: &[Named],
        push: &str,
    ) -> Vec<Claim> {
        order
            .claiming(named, push)
            .into_iter()
            .map(|claimed| Claim {
                principal: Principal {
                    writer: claimed.writer,
                    commit: claimed.commit,
                    counter: claimed.counter,
                },
                header: claimed.header,
                signature: claimed.signature,
                cells: claimed.cells,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub fn framing(
        &mut self,
        order: &mut Order<'_, '_>,
        (named, whole): (&[Named], bool),
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        if order.room.silenced() {
            return None;
        }
        let named = Self::stated(order, named);
        let name = self.stream.name();
        let body = body(name, &named);
        let deletes: Vec<[u8; 32]> = order.room.deletes().map(|(digest, ..)| *digest).collect();
        let facts = &order.facts;
        let (writes, motions) = facts.keyed(&named)?;
        let values = named.iter().map(|write| write.value.clone()).collect();
        let frame = order.room.compose(
            (writes, motions, values),
            (body, whole),
            (principal.writer, principal.commit, principal.counter),
            deletes,
            (
                &mut |header| {
                    let digest = digest(name, &header_bytes(header));
                    (digest, sign(&digest))
                },
                &mut &*facts,
            ),
        );
        for ((op, write), named) in frame.writes.iter().enumerate().zip(&named) {
            if !named.own
                && !named.field.is_empty()
                && named.motion == Motion::Stay
                && write.effect == Effect::Reset
            {
                let op = u32::try_from(op).unwrap_or(u32::MAX);
                order
                    .room
                    .own(&write.cell, (frame.header.author, frame.header.turn, op));
            }
        }
        order.facts.framed();
        self.keep(&frame);
        let stream = self.stream;
        for &link in stream.links.keys() {
            self.cross(order, link, &frame);
        }
        Some(frame)
    }

    /// docs/spec/fields/ids.yaml, Owner; docs/spec/sync/peers.yaml, Checked
    fn lying(&self, header: &Header) -> bool {
        self.members
            .key(header.author)
            .is_some_and(|key| !header.written(key))
    }

    /// docs/spec/sync/peers.yaml, Signed
    pub(super) fn signed(&self, header: &Header, signature: &[u8; 64]) -> bool {
        self.members
            .key(header.author)
            .is_some_and(|key| seal::roomed_by(key, &header.digest, signature))
    }
}
