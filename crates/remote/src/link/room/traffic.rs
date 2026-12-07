//! What crosses the links: this end's own writes, the frames it takes, and where each goes.

use super::types::{Message, Motion, Named, Principal};
use super::wired::Wired;
use super::{BTreeSet, Frame, Head, Header, Out, Sign, Stream, Taken, Write, packed};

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
        if self.silenced() {
            return None;
        }
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let frame = self.room.write(
            writes,
            body,
            (principal.writer, principal.counter),
            deletes,
            sign,
        );
        self.owe(principal);
        self.sent(&frame);
        Some(frame)
    }

    /// This device's own record `principal`, framed here, is owed its answer.
    pub(super) fn owe(&mut self, principal: Principal) {
        if principal != Principal::default() {
            self.owed.insert((principal.writer, principal.counter));
        }
    }

    /// docs/spec/sync/peers.yaml, Released: of this device's own records, those queued whose answer
    /// has not come, as a reopen finds its queue: the frames this room kept of any other are free
    /// to go once decided.
    pub fn owing(&mut self, queued: &mut dyn Iterator<Item = Principal>) {
        self.owed = queued
            .map(|principal| (principal.writer, principal.counter))
            .collect();
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment answered this device's own record
    /// `principal`, applied or rejected: its frame no longer waits on a verdict.
    pub fn answered(&mut self, principal: Principal) {
        if self.owed.remove(&(principal.writer, principal.counter)) {
            self.room.answered(&principal.writer, principal.counter);
        }
    }

    /// This end's own frame, written: kept, and crossed to every link.
    pub(super) fn sent(&mut self, frame: &Frame) {
        self.keep(frame);
        self.carry(&frame.header);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(link, frame);
        }
    }

    /// `writes` of the frame `header` heads by their cells' names, as its author signed them: each
    /// with the motion it made, and an arrival's writes of its row stating no epoch.
    pub(super) fn spoken(&self, header: &Header, writes: &[Write]) -> Vec<Named> {
        let mut named: Vec<Named> = Vec::with_capacity(writes.len());
        let values = self.values.get(&(header.author, header.turn));
        for (op, write) in writes.iter().enumerate() {
            let Some(mut name) = self.cells.name(write) else {
                continue;
            };
            name.value = values.and_then(|values| values.get(op)).cloned().flatten();
            if let Some(motion) = self
                .moved
                .motions
                .get(&(header.author, header.turn, write.cell))
            {
                name.motion = *motion;
            }
            named.push(name);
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
    pub(super) fn cross(&mut self, link: u32, frame: &Frame) {
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        if self.withheld.contains(&far.author.account) {
            self.counts.withheld += 1;
            return;
        }
        let header = &frame.header;
        if header.era.successions < far.first {
            return;
        }
        let anchor = (header.era.successions, header.anchor);
        if far.log.is_none_or(|log| anchor > log) {
            far.ahead
                .insert((anchor.0, anchor.1, header.author, header.turn));
            self.counts.ahead += 1;
            return;
        }
        self.held_by(link, frame.header.author, frame.header.turn);
        if self.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let writes = if self.room.bodied(frame.header.author, frame.header.turn) {
            self.counts.bodies += 1;
            Some(frame.writes.clone())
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
        let taken = self.taking(link, frame);
        self.proving();
        taken
    }

    pub(super) fn taking(&mut self, link: Option<u32>, frame: &Frame) -> Taken {
        self.counts.taken += 1;
        let taken = self.room.take(frame);
        let header = &frame.header;
        if let Some(link) = link {
            self.held_by(link, header.author, header.turn);
        }
        self.verdicted(header.author, header.turn);
        if taken == Taken::Placed && self.room.live(header.author, header.turn) {
            self.ask(link, header.author, header.turn);
        }
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed => return taken,
            Taken::Convicted => {
                self.keep(frame);
                self.counts.refused += 1;
                return taken;
            }
            Taken::Split => {
                self.counts.refused += 1;
                return taken;
            }
        }
        self.carry(header);
        if !self.room.relays(header) {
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
                self.cross(other, frame);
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
    pub(super) fn headed(&mut self, header: &Header, signature: [u8; 64]) {
        self.counts.headers += 1;
        let taken = self.room.take_header(header, signature);
        self.verdicted(header.author, header.turn);
        if matches!(taken, Taken::Headed | Taken::Convicted) {
            self.kept.frame(
                (header.author, header.turn),
                Wired::Frame {
                    header: header.clone(),
                    signature,
                    writes: None,
                }
                .encode(),
            );
        }
        if taken != Taken::Headed {
            if matches!(taken, Taken::Convicted | Taken::Split) {
                self.counts.refused += 1;
            }
            return;
        }
        self.carry(header);
        if !self.room.relays(header) {
            return;
        }
        let frame = Frame {
            header: header.clone(),
            signature,
            writes: Vec::new(),
        };
        let takers: Vec<u32> = self
            .links
            .iter()
            .filter(|(_, far)| far.takes.contains(&header.author))
            .map(|(link, _)| *link)
            .collect();
        for link in takers {
            self.cross(link, &frame);
        }
    }
}
