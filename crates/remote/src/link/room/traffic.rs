//! What crosses the links: this end's own writes, the rows they move, the frames it takes, and where
//! each goes.

use storage::room::{Event, Order, Record};

use super::types::{Message, Motion, Named, Principal};
use super::wired::{body, digest, header_bytes};
use super::{
    BTreeMap, BTreeSet, Digest, Effect, Frame, Greeted, Head, Header, Image, Out, Presence, Push,
    Sign, Stream, Taken, Value, Write, packed,
};

/// Whether a row, given its image, is the room's at a place of [`frames`]' streams.
pub type Ours<'a> = dyn Fn(usize, &str, &str, Option<&Value>) -> bool + 'a;

/// What frames a room's writes at a place of [`frames`]' streams, given its stream and its order
/// lent in the commit's transaction, answering the frame's digest, none where that stream writes
/// no frame (docs/spec/sync/peers.yaml, Forked).
pub type Framer<'a> =
    dyn FnMut(usize, &mut Stream, &mut Order<'_, '_>, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/sync/peers.yaml, Projected, Departed: the commit of `push`, whose run wrote `written`,
/// projected into the room of each of `streams` inside that commit's transaction, `event`, each
/// room's order lent to it once a pass: `ours` answering whether a row, given its whole image, is
/// the room's at that place, framed by `frame` (given the room's place, its stream, its order and
/// its writes, it answers the frame's digest). A room the record moves a row out of frames first,
/// its departures and the rest of its projection in its one frame, so the arrival of that row
/// elsewhere names that frame's digest; a room the record writes nothing of frames nothing.
///
/// # Errors
/// A room's event that failed in the commit's transaction, which fails the commit: a room whose
/// order an earlier event dropped is seated again from its records first, so only the store's
/// failure, or a record of it that does not decode, fails a commit.
pub fn frames(
    event: &Event<'_, '_>,
    streams: &mut [&mut Stream],
    (push, written, held): Record<'_>,
    ours: &Ours<'_>,
    frame: &mut Framer<'_>,
) -> Result<(), storage::StorageError> {
    let mut departed: BTreeMap<(String, String), [u8; 32]> = BTreeMap::new();
    let mut framed: BTreeSet<usize> = BTreeSet::new();
    for leaving in [true, false] {
        for (at, stream) in streams.iter_mut().enumerate() {
            if framed.contains(&at) {
                continue;
            }
            let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
            let moved = stream.lend_in(event, |stream, order| {
                let mut named = stream.departing_rows(order, push, &ours);
                if leaving == named.is_empty() {
                    return None;
                }
                let left: Vec<(String, String)> = named
                    .iter()
                    .map(|departure| (departure.table.clone(), departure.row.clone()))
                    .collect();
                named.extend(stream.projected(order, (push, written, held), &ours));
                if named.is_empty() {
                    return Some(None);
                }
                stream.arriving(order, &departed, &mut named);
                Some(frame(at, stream, order, &named).map(|digest| (left, digest)))
            })?;
            let Some(moved) = moved else {
                continue;
            };
            framed.insert(at);
            if let Some((left, digest)) = moved {
                for row in left {
                    departed.insert(row, digest);
                }
            }
        }
    }
    Ok(())
}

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
                &mut |_| (writes.take().unwrap_or_default(), Vec::new(), Vec::new()),
                body,
                (principal.writer, principal.counter),
                deletes,
                (sign, &mut &order.facts),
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
    pub(super) fn spoken(order: &Order<'_, '_>, header: &Header, writes: &[Write]) -> Vec<Named> {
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
                motion: order.room.motion(header.author, header.turn, op),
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
        self.lend(|_, order| Self::spoken(order, &frame.header, &frame.writes))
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
            Some(Self::spoken(order, &frame.header, &frame.writes))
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
        let taken = order.room.take(frame, &mut &order.facts);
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
            motions: Vec::new(),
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

    /// docs/spec/sync/peers.yaml, Departed: the departure of the row `(table, row)` from this room,
    /// its id alone, stating the epoch it leaves; none where the row is not here.
    pub fn departure(&mut self, table: &str, row: &str) -> Option<Named> {
        self.lend(|stream, order| stream.departing(order, table, row))
            .flatten()
    }

    fn departing(&self, order: &Order<'_, '_>, table: &str, row: &str) -> Option<Named> {
        let Presence::Here(epoch) = order.stands(table, row).0 else {
            return None;
        };
        Some(Named {
            table: table.to_owned(),
            row: row.to_owned(),
            field: String::new(),
            own: false,
            effect: Effect::Reset,
            epoch,
            motion: Motion::Depart,
            value: None,
        })
    }

    /// docs/spec/sync/peers.yaml, Projected, Departed: the departures of the rows `push` moved out
    /// of this room: each row this end met here and holds here whose image `ours` no longer
    /// answers is this room's, its id alone.
    pub(super) fn departing_rows(
        &self,
        order: &Order<'_, '_>,
        push: &Push,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        push.after_images
            .iter()
            .filter_map(|image| match image {
                Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } if !ours(table, row_id, Some(value)) && self.holding(order, table, row_id) => {
                    self.departing(order, table, row_id)
                }
                Image::Value { .. } | Image::Deleted { .. } => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: `named`, a record's projection into this room, made
    /// the arrival of each row it writes that the record's departures, by row and digest, moved
    /// out of another room and that this end does not hold here.
    pub(super) fn arriving(
        &self,
        order: &Order<'_, '_>,
        departed: &BTreeMap<(String, String), [u8; 32]>,
        named: &mut Vec<Named>,
    ) {
        let arrived: Vec<(String, String, [u8; 32])> = departed
            .iter()
            .filter(|((table, row), _)| {
                named
                    .iter()
                    .any(|write| write.table == *table && write.row == *row)
                    && (!self.holding(order, table, row)
                        || order.stands(table, row).0 == Presence::Departed)
            })
            .map(|((table, row), digest)| (table.clone(), row.clone(), *digest))
            .collect();
        for (table, row, departure) in arrived {
            Self::arrival(&table, &row, departure, named);
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: `named`, the row's whole state as its mover holds it,
    /// made the arrival of `(table, row)` from the departure `departure`: led by the row's own
    /// cell naming that departure, its writes of the row in the epoch the arrival opens.
    pub fn arrival(table: &str, row: &str, departure: [u8; 32], named: &mut Vec<Named>) {
        for write in named
            .iter_mut()
            .filter(|write| write.table == table && write.row == row)
        {
            write.epoch = None;
        }
        named.insert(
            0,
            Named {
                table: table.to_owned(),
                row: row.to_owned(),
                field: String::new(),
                own: false,
                effect: Effect::Reset,
                epoch: None,
                motion: Motion::Arrive(departure),
                value: None,
            },
        );
    }

    /// `named` with each staying write stating the epoch this end holds its row in, an arrival's
    /// writes of its row and every motion as given.
    pub(super) fn stated(&self, order: &Order<'_, '_>, named: &[Named]) -> Vec<Named> {
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        named
            .iter()
            .map(|write| {
                let mut stated = write.clone();
                if write.motion == Motion::Stay
                    && !arrived.contains(&(write.table.as_str(), write.row.as_str()))
                {
                    stated.epoch = order.stands(&write.table, &write.row).1;
                }
                stated
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's own undecided departures a standing
    /// undecided departure of the same epoch outranks, each once, whose arrivals elsewhere it
    /// withdraws; only rows whose departures moved since the last read are judged. A departure the
    /// marks decided moved the row at the deployment, whose landing states where it stands.
    pub fn lost(&mut self) -> Vec<[u8; 32]> {
        self.lend(|_, order| order.lost()).unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's verdict withdrawing its own arrival that
    /// names the lost departure `departure`, framed and sent; none where it holds no such arrival
    /// or writes no frame.
    pub fn withdraw(
        &mut self,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        let (table, row, epoch) = self
            .lend(|_, order| {
                let (unit, epoch) = order.room.moves().own(departure)?;
                let (table, row, _) = order.facts.spell(unit)?;
                Some((table, row, *epoch))
            })
            .flatten()?;
        let withdrawal = Named {
            table,
            row,
            field: String::new(),
            own: false,
            effect: Effect::Reset,
            epoch: Some(epoch),
            motion: Motion::Withdraw(epoch.digest),
            value: None,
        };
        self.frame(&[withdrawal], Principal::default(), sign)
    }

    /// docs/spec/sync/peers.yaml, Ranked: one fold unit of the row `(table, row)` an answer
    /// carried, landed whole and kept in this event's transaction, unless it repeats the unit's
    /// last landing the store keeps, which then moves nothing: `unit` names its plain fields
    /// (empty) or one collaborative field, `cells` each cell's name and source, `marks` the
    /// unit's marks. A source's op index is its write's place in the frame this end holds, the
    /// first where it holds none, whose turn the marks decide. A source whose frame inserted the
    /// row under the id its author minted names the row's hosted id landing (Released): the marks
    /// decide that frame's writes at every unit of the minted row too, so the row its insert
    /// brought goes as the hosted one lands, never showing twice. `epoch` is the row's epoch the
    /// answer's plain unit states (Departed), which every unit of the row lands under.
    ///
    /// Every unit of `rows`, each row's table, id and units, lands in one event, so an answer
    /// costs one store transaction a room however many rows and units it carries.
    pub fn land(&mut self, rows: &[(&str, &str, &[super::wired::Unit])]) {
        if rows.is_empty() {
            return;
        }
        self.lend(|_, order| order.land(rows));
    }

    /// `named` keyed as this end keys cells, a cell met first keyed now: a harness that writes and
    /// takes by key names its cells in its own order first.
    pub fn number(&mut self, named: &[Named]) -> Vec<Write> {
        self.lend(|_, order| {
            named
                .iter()
                .filter_map(|write| {
                    Some(Write {
                        cell: order.facts.cell(
                            (&write.table, &write.row, &write.field),
                            write.own,
                            write.epoch,
                            true,
                        )?,
                        effect: write.effect,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
    }

    /// A record's writes to rows `ours` answers are this room's, by name
    /// (docs/spec/sync/peers.yaml, Projected): what its run wrote, `written`, never the rest of the
    /// row its after-image holds (Effects), so a value another account's write rendered into the
    /// store's row never goes as this end's own.
    pub fn project(
        &mut self,
        record: Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        self.lend(|stream, order| stream.projected(order, record, ours))
            .unwrap_or_default()
    }

    /// [`Self::project`] in the event under way, on its order.
    pub(super) fn projected(
        &self,
        order: &Order<'_, '_>,
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        let named = Named::project((push, written, held), ours);
        self.stated(order, &named)
    }

    /// docs/spec/sync/peers.yaml, Ranked, Room: this end's own write of `named`, its body's digest
    /// and its header's under the room's id, the header signed by `sign` (the device key's
    /// signature of a digest), then sent as [`Self::write`] sends; none once a proof this end holds
    /// convicts it (Forked).
    pub fn frame(
        &mut self,
        named: &[Named],
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        self.lend(|stream, order| stream.framing(order, named, principal, sign))
            .flatten()
    }

    /// [`Self::frame`] in the event under way, on its order.
    pub fn framing(
        &mut self,
        order: &mut Order<'_, '_>,
        named: &[Named],
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        if order.room.convicts(self.me) {
            return None;
        }
        let named = self.stated(order, named);
        let body = body(&self.name, &named);
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let name = &self.name;
        let facts = &order.facts;
        let mut admitted = true;
        let frame = order.room.compose(
            &mut |header| {
                let values = named.iter().map(|write| write.value.clone()).collect();
                let keyed = facts.keyed(header, &named);
                admitted &= keyed.is_some();
                let (writes, motions) = keyed.unwrap_or_default();
                (writes, motions, values)
            },
            body,
            (principal.writer, principal.counter),
            deletes,
            (
                &mut |header| {
                    let digest = digest(name, &header_bytes(header));
                    (digest, sign(&digest))
                },
                &mut &*facts,
            ),
        );
        if !admitted {
            return None;
        }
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
        self.sent(order, &frame);
        Some(frame)
    }

    /// Whether `signature` is the device key's the room's logs give `header`'s author, of the
    /// header's digest.
    pub(super) fn signed(&self, header: &Header, signature: &[u8; 64]) -> bool {
        self.keys
            .get(&header.author)
            .is_some_and(|key| seal::roomed_by(key, &header.digest, signature))
    }
}
