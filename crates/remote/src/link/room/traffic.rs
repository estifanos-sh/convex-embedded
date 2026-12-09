//! What crosses the links: this end's own writes, the frames it takes, and where each goes.

use storage::room::Order;

use super::persist::Read;
use super::types::{Message, Motion, Named, Principal};
use super::{BTreeSet, Frame, Greeted, Head, Header, Out, Sign, Stream, Taken, Write, packed};

impl Stream {
    /// This end's own write, built in the commit of its write, carrying every delete it holds
    /// unordered, then sent behind its burst's fence to every link that takes its author; none
    /// once a proof this end holds convicts it (docs/spec/sync/peers.yaml, Forked).
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: [u8; 32],
        principal: Principal,
        sign: &mut Sign<'_>,
    ) -> Option<Frame> {
        self.lend(|stream, order| {
            if order.room.convicts(stream.me) {
                return None;
            }
            let deletes: Vec<[u8; 32]> = stream.deletes.keys().copied().collect();
            let mut writes = Some(writes);
            let frame = order.room.compose(
                &mut |_| (writes.take().unwrap_or_default(), Vec::new()),
                body,
                (principal.writer, principal.counter),
                deletes,
                (sign, &mut Read(&order.facts)),
            );
            stream.sent(order, &frame);
            Some(frame)
        })
        .flatten()
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment answered this device's own record
    /// `principal`, applied or rejected: its frame no longer waits on a verdict, as its record in
    /// the store stopped waiting in the settle's commit.
    pub fn answered(&mut self, principal: Principal) {
        self.order(|room, _| room.answered(&principal.writer, principal.counter));
    }

    /// This end's own frame, written: kept, and crossed to every link.
    pub(super) fn sent(&mut self, order: &mut Order<'_, '_>, frame: &Frame) {
        order.facts.framed();
        self.keep(frame);
        self.carry(&frame.header);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(order, link, frame);
        }
    }

    /// `writes` of the frame `header` heads by their cells' names, as its author signed them: each
    /// with the motion it made, and an arrival's writes of its row stating no epoch.
    pub(super) fn spoken(
        &self,
        order: &Order<'_, '_>,
        header: &Header,
        writes: &[Write],
    ) -> Vec<Named> {
        let mut named: Vec<Named> = Vec::with_capacity(writes.len());
        for (op, write) in writes.iter().enumerate() {
            let Some((table, row, unit)) = order.facts.spell(write.unit()) else {
                continue;
            };
            let field = if let Some(field) = unit {
                field
            } else {
                let Some(field) = order.facts.field(&write.cell) else {
                    continue;
                };
                field
            };
            let op = u32::try_from(op).unwrap_or(u32::MAX);
            named.push(Named {
                table,
                row,
                field,
                own: write.unit().field.is_some(),
                effect: write.effect,
                epoch: write.cell.epoch(),
                motion: self
                    .moved
                    .motions
                    .get(&(header.author, header.turn, op))
                    .map_or(Motion::Stay, |(motion, _)| *motion),
                value: order.room.value(header.author, header.turn, op).cloned(),
            });
        }
        let arrived: BTreeSet<(String, String)> = named
            .iter()
            .filter(|name| matches!(name.motion, Motion::Arrive(_)))
            .map(|name| (name.table.clone(), name.row.clone()))
            .collect();
        if !arrived.is_empty() {
            for name in &mut named {
                if arrived.contains(&(name.table.clone(), name.row.clone())) {
                    name.epoch = None;
                }
            }
        }
        named
    }

    /// `frame`'s writes by their cells' names, as the wire carries them.
    pub fn spell(&mut self, frame: &Frame) -> Vec<Named> {
        self.lend(|stream, order| stream.spoken(order, &frame.header, &frame.writes))
            .unwrap_or_default()
    }

    pub(super) fn carry(&mut self, header: &Header) {
        for digest in &header.deletes {
            if self.deletes.contains_key(digest) {
                self.carriers
                    .entry(*digest)
                    .or_default()
                    .insert(header.author);
            }
        }
    }

    /// `frame` to `link`'s far end: nothing to an account this end withholds from, nothing anchored
    /// on a root before the first the far end holds a log of, which it would refuse, held back while
    /// it is anchored past the log the far end showed (docs/spec/sync/peers.yaml, Room), else
    /// whole, its header alone where this end holds no body of it (Projected); an own frame first
    /// behind the fence of its burst.
    pub(super) fn cross(&mut self, order: &mut Order<'_, '_>, link: u32, frame: &Frame) {
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            self.counts.withheld += 1;
            return;
        }
        let header = &frame.header;
        let anchor = (header.era.successions, header.anchor);
        let log = match far.greeted {
            Greeted::Held { first, .. } if header.era.successions < first => return,
            Greeted::Held { log, .. } => Some(log),
            Greeted::Awaited => None,
        };
        if log.is_none_or(|log| anchor > log) {
            far.ahead
                .insert((anchor.0, anchor.1, header.author, header.turn));
            self.counts.ahead += 1;
            return;
        }
        self.held_by(link, frame.header.author, frame.header.turn);
        if order.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let writes = if order.room.bodied(frame.header.author, frame.header.turn) {
            self.counts.bodies += 1;
            Some(self.spoken(order, &frame.header, &frame.writes))
        } else {
            self.counts.headers += 1;
            None
        };
        self.out.push(Out::Send {
            link,
            message: Box::new(Message::Frame {
                header: frame.header.clone(),
                signature: frame.signature,
                writes,
            }),
        });
    }

    /// A frame another end sent or relayed, over `link` or from the deployment's lane: placed,
    /// then streamed to the links that take its author and headed to the others; a fork it proves
    /// sent round (docs/spec/sync/peers.yaml, Forked).
    pub fn take(&mut self, link: Option<u32>, frame: &Frame) -> Taken {
        self.lend(|stream, order| {
            let taken = stream.taking(order, link, frame);
            stream.proving(order);
            taken
        })
        .unwrap_or(Taken::Held)
    }

    pub(super) fn taking(
        &mut self,
        order: &mut Order<'_, '_>,
        link: Option<u32>,
        frame: &Frame,
    ) -> Taken {
        self.counts.taken += 1;
        let taken = order.room.take(frame, &mut Read(&order.facts));
        let header = &frame.header;
        if let Some(link) = link {
            self.held_by(link, header.author, header.turn);
        }
        self.verdicted(order, header.author, header.turn);
        if taken == Taken::Placed && order.room.live(header.author, header.turn) {
            self.ask(link, header.author, header.turn);
        }
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed => return taken,
            Taken::Convicted => {
                self.kept.frames.insert((header.author, header.turn));
                self.counts.refused += 1;
                return taken;
            }
            Taken::Split => {
                self.counts.refused += 1;
                return taken;
            }
        }
        self.carry(header);
        if !order.room.relays(header) {
            return taken;
        }
        let author = packed(header.author);
        if let Some(link) = link
            && self
                .routes
                .route(author)
                .is_none_or(|route| route.via.is_none())
        {
            self.routes.chose(author, Some(link));
        }
        self.routes.placed(author, header.turn);
        let others: Vec<u32> = self
            .links
            .keys()
            .copied()
            .filter(|other| Some(*other) != link)
            .collect();
        for other in others {
            let Some(far) = self.links.get(&other) else {
                continue;
            };
            if self.withheld.contains(&far.author.account) {
                self.counts.withheld += 1;
                continue;
            }
            if far.takes.contains(&header.author) {
                self.cross(order, other, frame);
            } else if let Some(heads) = self.heads.durable(
                other,
                Head {
                    author,
                    turn: header.turn,
                },
            ) {
                self.counts.heads += 1;
                self.out.push(Out::Send {
                    link: other,
                    message: Box::new(Message::Heads { heads }),
                });
            }
        }
        taken
    }

    /// docs/spec/sync/peers.yaml, Projected, Forked: a frame whose body the sending end no longer
    /// held, its signed header alone: kept for the body that a later take brings, placing nothing
    /// and waited on by nothing, and streamed on as a header to the links that take its author.
    pub(super) fn headed(
        &mut self,
        order: &mut Order<'_, '_>,
        header: &Header,
        signature: [u8; 64],
    ) {
        self.counts.headers += 1;
        let taken = order.room.take_header(header, signature);
        self.verdicted(order, header.author, header.turn);
        match taken {
            Taken::Headed => {
                self.taken.insert((header.author, header.turn));
            }
            Taken::Convicted => {
                self.kept.frames.insert((header.author, header.turn));
            }
            Taken::Placed | Taken::Held | Taken::Waits | Taken::Split => {}
        }
        if taken != Taken::Headed {
            if matches!(taken, Taken::Convicted | Taken::Split) {
                self.counts.refused += 1;
            }
            return;
        }
        self.carry(header);
        if !order.room.relays(header) {
            return;
        }
        let frame = Frame {
            header: header.clone(),
            signature,
            writes: Vec::new(),
            values: Vec::new(),
        };
        let takers: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| far.takes.contains(&header.author))
            .map(|(link, _)| *link)
            .collect();
        for link in takers {
            self.cross(order, link, &frame);
        }
    }
}
