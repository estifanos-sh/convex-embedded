//! docs/spec/sync/peers.yaml, Projected

use storage::room::{Event, Order, Record};

use super::reading::{Delta, Draft, Effect as Change};
use super::types::{Message, Motion, Named, Principal};
use super::wired::{body, digest, header_bytes};
use super::{
    BTreeMap, BTreeSet, Digest, Effect, Frame, Greeted, Head, Header, Image, Moved, Out, Presence,
    Push, Sign, Stream, Taken, Value, Write,
};

/// docs/spec/sync/peers.yaml, Projected
pub type Ours<'a> =
    dyn Fn(usize, &str, &str, Option<&Value>) -> Result<bool, storage::StorageError> + 'a;

/// docs/spec/sync/peers.yaml, Projected, Departed
pub type Stood<'a> = dyn Fn(&str, &str) -> Option<&'a Value> + 'a;

/// docs/spec/sync/peers.yaml, Forked
pub type Framer<'a> =
    dyn FnMut(usize, &mut Draft<'_>, &mut Order<'_, '_>, &[Named]) -> Option<[u8; 32]> + 'a;

/// docs/spec/sync/peers.yaml, Projected, Departed
pub fn frames(
    event: &Event<'_, '_>,
    streams: &[&Stream],
    (push, written, held): Record<'_>,
    (ours, stood): (&Ours<'_>, &Stood<'_>),
    frame: &mut Framer<'_>,
) -> Result<(Moved, Vec<Delta>), storage::StorageError> {
    let mut shown = Moved::default();
    let concerned = concerned(streams, (push, written), (ours, stood))?;
    let mut streams: Vec<_> = streams.iter().map(|stream| stream.reading()).collect();
    let mut departed: BTreeMap<(String, String), [u8; 32]> = BTreeMap::new();
    let mut framed: BTreeSet<usize> = BTreeSet::new();
    for leaving in [true, false] {
        for (at, stream) in streams.iter_mut().enumerate() {
            if framed.contains(&at) || !concerned.contains(&at) {
                continue;
            }
            let ours = |table: &str, row: &str, value: Option<&Value>| ours(at, table, row, value);
            let moved = stream.lend_in(event, |stream, order| {
                let mut named = match stream.departing_rows(order, push, &ours) {
                    Ok(named) => named,
                    Err(error) => {
                        order.facts.fail(error);
                        return None;
                    }
                };
                if leaving == named.is_empty() {
                    return None;
                }
                let left: Vec<(String, String)> = named
                    .iter()
                    .map(|departure| (departure.table.clone(), departure.row.clone()))
                    .collect();
                match Draft::projected(order, (push, written, held), &ours) {
                    Ok(projected) => named.extend(projected),
                    Err(error) => {
                        order.facts.fail(error);
                        return None;
                    }
                }
                if named.is_empty() {
                    return Some(None);
                }
                stream.arriving(order, &departed, &mut named);
                Some(frame(at, stream, order, &named).map(|digest| (left, digest)))
            })?;
            shown.join(moved.1);
            let Some(moved) = moved.0 else {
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
    Ok((shown, streams.into_iter().map(Draft::finish).collect()))
}

/// docs/spec/sync/peers.yaml, Projected, Departed
/// docs/spec/sync/peers.yaml, Projected, Departed
fn concerned(
    streams: &[&Stream],
    (push, written): (&Push, &storage::Writes),
    (ours, stood): (&Ours<'_>, &Stood<'_>),
) -> Result<BTreeSet<usize>, storage::StorageError> {
    let claiming = |table: &str, row: &str, value: Option<&Value>| {
        let mut rooms = BTreeSet::new();
        for at in 0..streams.len() {
            if ours(at, table, row, value)? {
                rooms.insert(at);
            }
        }
        Ok::<_, storage::StorageError>(rooms)
    };
    let inserted = push.inserted();
    let mut rooms = BTreeSet::new();
    for image in &written.images {
        let (table, row) = match image {
            Image::Value { table, row_id, .. } | Image::Deleted { table, row_id } => {
                (table.as_str(), row_id.as_str())
            }
        };
        let Image::Value {
            value: Value::Object(set),
            ..
        } = image
        else {
            rooms.extend(claiming(table, row, None)?);
            continue;
        };
        let whole = push.after_images.iter().find_map(|after| match after {
            Image::Value {
                table: at,
                row_id,
                value,
                ..
            } if at == table && row_id == row => Some(value),
            Image::Value { .. } | Image::Deleted { .. } => None,
        });
        let homes = claiming(table, row, whole)?;
        if !inserted.contains(&(table, row)) {
            let moved = match whole {
                Some(Value::Object(whole)) => {
                    let mut kept = whole.clone();
                    for (field, _) in set.iter() {
                        kept.remove(field);
                    }
                    let kept = Value::Object(kept);
                    let held = streams
                        .iter()
                        .any(|stream| stream.tables.contains_key(table));
                    let mut left = homes.is_empty() && held;
                    for at in &homes {
                        left |= !ours(*at, table, row, Some(&kept))?;
                    }
                    left
                }
                _ => true,
            };
            if moved {
                rooms.extend(claiming(table, row, stood(table, row))?);
            }
        }
        rooms.extend(homes);
    }
    for (table, row) in push
        .fields
        .iter()
        .map(|field| (&field.table, &field.row_id))
        .chain(push.held.iter().map(|held| (&held.table, &held.row_id)))
    {
        rooms.extend(claiming(table, row, None)?);
    }
    Ok(rooms)
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Forked
    pub fn write(
        &mut self,
        writes: Vec<Write>,
        body: ([u8; 32], bool),
        principal: Principal,
        sign: &mut Sign<'_>,
    ) -> Result<Option<Frame>, storage::StorageError> {
        Ok(self
            .lend(|stream, order| {
                if order.room.silenced() {
                    return None;
                }
                let deletes: Vec<[u8; 32]> =
                    order.room.deletes().map(|(digest, ..)| *digest).collect();
                let mut writes = Some(writes);
                let frame = order.room.compose(
                    &mut |_| (writes.take().unwrap_or_default(), Vec::new(), Vec::new()),
                    body,
                    (principal.writer, principal.commit, principal.counter),
                    deletes,
                    (sign, &mut &order.facts),
                );
                stream.sent(order, &frame);
                Some(frame)
            })?
            .0)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn answered(&mut self, principal: Principal) -> Result<Moved, storage::StorageError> {
        Ok(self
            .order(None, |room, _| {
                room.answered(&principal.writer, principal.counter);
            })?
            .1)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn sent(&mut self, order: &mut Order<'_, '_>, frame: &Frame) {
        order.facts.framed();
        self.keep(frame);
        let links: Vec<u32> = self.links.keys().copied().collect();
        for link in links {
            self.cross(order, link, frame);
        }
    }
}

impl Stream {
    /// docs/spec/sync/link.yaml, Framed
    pub fn spell(&mut self, frame: &Frame) -> Result<Vec<Named>, storage::StorageError> {
        Ok(self
            .lend(|_, order| order.spoken(&frame.header, &frame.writes))?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Room
    pub(super) fn cross(&mut self, order: &mut Order<'_, '_>, link: u32, frame: &Frame) {
        if !self.connected(link) {
            return;
        }
        let Some(account) = self.links.get(&link).map(|far| far.author.account) else {
            return;
        };
        if self.withholds(order.room, account) {
            self.counts.withheld += 1;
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
            self.ahead(link, (anchor.0, anchor.1, header.author, header.turn), true);
            self.counts.ahead += 1;
            return;
        }
        self.held_by(link, frame.header.author, frame.header.turn);
        if order.room.send(frame.header.author, frame.header.turn) {
            self.out.push(Out::Fence);
        }
        let writes = if order.room.bodied(frame.header.author, frame.header.turn) {
            self.counts.bodies += 1;
            Some(order.spoken(&frame.header, &frame.writes))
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
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Forked
    pub fn take(
        &mut self,
        link: Option<u32>,
        frame: &Frame,
    ) -> Result<Taken, storage::StorageError> {
        Ok(self
            .lend(|stream, order| {
                let taken = stream.taking(order, link, frame);
                stream.proving(order);
                taken
            })?
            .0)
    }
}

impl Draft<'_> {
    pub(super) fn taking(
        &mut self,
        order: &mut Order<'_, '_>,
        link: Option<u32>,
        frame: &Frame,
    ) -> Taken {
        self.counts.taken += 1;
        let lying = self.lying(&frame.header);
        let taken = order.room.take(frame, &mut &order.facts, lying);
        let header = &frame.header;
        if let Some(link) = link {
            self.held_by(link, header.author, header.turn);
        }
        self.verdicted(order, header.author, header.turn);
        if taken == Taken::Placed && order.room.live(header.author, header.turn) {
            self.ask(order.room, link, header.author, header.turn);
        }
        match taken {
            Taken::Placed | Taken::Waits => self.keep(frame),
            Taken::Held | Taken::Headed => return taken,
            Taken::Convicted => {
                self.kept.insert((header.author, header.turn));
                self.counts.refused += 1;
                return taken;
            }
            Taken::Split => {
                self.counts.refused += 1;
                return taken;
            }
        }
        if !order.room.relays(header) {
            return taken;
        }
        let author = header.author.packed();
        self.out.edit(Change::Placed(author, header.turn, link));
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
            if self.withholds(order.room, far.author.account) {
                self.counts.withheld += 1;
                continue;
            }
            if self.takes(other, header.author) {
                self.cross(order, other, frame);
            } else {
                self.out.edit(Change::Durable(
                    other,
                    Head {
                        author,
                        turn: header.turn,
                    },
                ));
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
        self.counts.headers += 1;
        let taken = order
            .room
            .take_header(header, signature, self.lying(header));
        self.verdicted(order, header.author, header.turn);
        match taken {
            Taken::Headed | Taken::Convicted => {
                self.kept.insert((header.author, header.turn));
            }
            Taken::Placed | Taken::Held | Taken::Waits | Taken::Split => {}
        }
        if taken != Taken::Headed {
            if matches!(taken, Taken::Convicted | Taken::Split) {
                self.counts.refused += 1;
            }
            return;
        }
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
            .filter(|(link, _)| self.takes(**link, header.author))
            .map(|(link, _)| *link)
            .collect();
        for link in takers {
            self.cross(order, link, &frame);
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed
    pub fn departure(
        &mut self,
        table: &str,
        row: &str,
    ) -> Result<Option<Named>, storage::StorageError> {
        Ok(self.lend(|_, order| Draft::departing(order, table, row))?.0)
    }
}

impl Draft<'_> {
    fn departing(order: &Order<'_, '_>, table: &str, row: &str) -> Option<Named> {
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

    /// docs/spec/sync/peers.yaml, Projected, Departed
    pub(super) fn departing_rows(
        &self,
        order: &Order<'_, '_>,
        push: &Push,
        ours: &storage::room::Ours<'_>,
    ) -> Result<Vec<Named>, storage::StorageError> {
        let mut named = Vec::new();
        for image in &push.after_images {
            if let Image::Value {
                table,
                row_id,
                value,
                ..
            } = image
                && order.holding(&self.tables, table, row_id)
                && !ours(table, row_id, Some(value))?
                && let Some(departing) = Self::departing(order, table, row_id)
            {
                named.push(departing);
            }
        }
        Ok(named)
    }

    /// docs/spec/sync/peers.yaml, Departed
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
                    && (!order.holding(&self.tables, table, row)
                        || order.stands(table, row).0 == Presence::Departed)
            })
            .map(|((table, row), digest)| (table.clone(), row.clone(), *digest))
            .collect();
        for (table, row, departure) in arrived {
            Stream::arrival(&table, &row, departure, named);
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed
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
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected; docs/spec/storage/ids.md, First
    pub(super) fn stated(order: &Order<'_, '_>, named: &[Named]) -> Vec<Named> {
        let filed: Vec<Named> = named
            .iter()
            .map(|write| Named {
                row: order.facts.filed(&write.table, &write.row).into_owned(),
                ..write.clone()
            })
            .collect();
        let arrived: BTreeSet<(&str, &str)> = filed
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        filed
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
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed
    pub fn lost(&mut self) -> Result<Vec<[u8; 32]>, storage::StorageError> {
        Ok(self.lend(|_, order| order.lost())?.0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected
    pub fn lost_in(
        &mut self,
        event: &Event<'_, '_>,
    ) -> Result<(Vec<[u8; 32]>, Moved), storage::StorageError> {
        if !event.departed(self.order) {
            return Ok((Vec::new(), Moved::default()));
        }
        self.lend_in(event, |_, order| order.lost())
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed
    pub fn withdraw(
        &mut self,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Result<Option<Frame>, storage::StorageError> {
        Ok(self
            .lend(|stream, order| stream.withdrawn(order, departure, sign))?
            .0)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected
    pub fn withdraw_in(
        &mut self,
        event: &Event<'_, '_>,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Result<(Option<Frame>, Moved), storage::StorageError> {
        self.lend_in(event, |stream, order| {
            stream.withdrawn(order, departure, sign)
        })
    }

    fn withdrawn(
        &mut self,
        order: &mut Order<'_, '_>,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        let (unit, epoch) = order.room.arrived(departure)?;
        let (table, row, _) = order.facts.spell(&unit)?;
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
        // docs/spec/sync/peers.yaml, Ranked, Superseded
        self.framing(order, (&[withdrawal], true), Principal::default(), sign)
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Ranked
    #[cfg(feature = "counters")]
    pub fn land(
        &mut self,
        rows: &[(&str, &str, &[super::wired::Unit])],
    ) -> Result<Moved, storage::StorageError> {
        let store = std::sync::Arc::clone(&self.store);
        let mut reading = self.reading();
        let moved = store.rooms().event(|event| reading.land_in(event, rows))?;
        let landing = reading.finish();
        self.publish(landing);
        Ok(moved)
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/sync/pages.yaml, Echo
    pub fn land_in(
        &mut self,
        event: &Event<'_, '_>,
        rows: &[(&str, &str, &[super::wired::Unit])],
    ) -> Result<Moved, storage::StorageError> {
        if rows.is_empty() {
            return Ok(Moved::default());
        }
        let (named, mut moved) = self.lend_in(event, |_, order| order.land(rows))?;
        moved.rows.extend(named.rows);
        moved.paired.extend(named.hosted);
        Ok(moved)
    }
}

impl Stream {
    /// docs/spec/sync/link.yaml, Framed
    pub fn number(&mut self, named: &[Named]) -> Result<Vec<Write>, storage::StorageError> {
        Ok(self
            .lend(|_, order| {
                named
                    .iter()
                    .filter_map(|write| {
                        order.facts.write(
                            (&write.table, &write.row, &write.field),
                            write.own,
                            write.epoch,
                            write.effect,
                        )
                    })
                    .collect()
            })?
            .0)
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub fn project(
        &mut self,
        record: Record<'_>,
        ours: &storage::room::Ours<'_>,
    ) -> Result<Vec<Named>, storage::StorageError> {
        self.lend(|_, order| Draft::projected(order, record, ours))?
            .0
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Projected
    pub(super) fn projected(
        order: &Order<'_, '_>,
        (push, written, held): Record<'_>,
        ours: &storage::room::Ours<'_>,
    ) -> Result<Vec<Named>, storage::StorageError> {
        let named = Named::project((push, written, held), ours)?;
        Ok(Self::stated(order, &named))
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Ranked, Room
    pub fn frame(
        &mut self,
        (named, whole): (&[Named], bool),
        principal: Principal,
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Result<Option<Frame>, storage::StorageError> {
        Ok(self
            .lend(|stream, order| stream.framing(order, (named, whole), principal, sign))?
            .0)
    }
}

impl Draft<'_> {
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
        let body = body(&self.name, &named);
        let deletes: Vec<[u8; 32]> = order.room.deletes().map(|(digest, ..)| *digest).collect();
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
