//! Rows leaving and arriving, and the landing of a fold unit's answer.

use storage::room::{CellKey, Order, UnitKey, UnitLanded};

use super::cells::{Projection, Record};
use super::persist::Read;
use super::types::{Motion, Named, Principal};
use super::wired::{body, digest, header_bytes};
use super::{
    Author, BTreeMap, BTreeSet, Digest, Effect, Epoch, Frame, Header, Image, Marks, Presence, Push,
    Reference, Stream, Value, Write,
};

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed: the departure of the row `(table, row)` from this room,
    /// its id alone, stating the epoch it leaves; none where the row is not here.
    pub fn departure(&mut self, table: &str, row: &str) -> Option<Named> {
        self.lend(|stream, order| stream.departing(order, table, row))
            .flatten()
    }

    fn departing(&self, order: &Order<'_, '_>, table: &str, row: &str) -> Option<Named> {
        let Presence::Here(epoch) = self.stands(order, table, row).0 else {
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
                        || self.stands(order, table, row).0 == Presence::Departed)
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
                    stated.epoch = self.stands(order, &write.table, &write.row).1;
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
        self.lend(|stream, order| stream.losing(order))
            .unwrap_or_default()
    }

    fn losing(&self, order: &mut Order<'_, '_>) -> Vec<[u8; 32]> {
        let mut found = Vec::new();
        let contested = order.room.moves_mut().contested();
        let room = &*order.room;
        for row in &contested {
            let Some(moves) = room.moves().row(row) else {
                continue;
            };
            let standing = |author: Author, turn: u32| {
                room.live(author, turn) && !room.decided(row, author, turn, &mut Read(&order.facts))
            };
            for ((author, turn), left, op) in moves.departures() {
                if author != self.me || !standing(author, turn) {
                    continue;
                }
                let Some(rank) = Self::rank(room, author, turn, op) else {
                    continue;
                };
                let beaten = moves.leaving(left).any(|(other, at, by)| {
                    standing(other, at)
                        && Self::rank(room, other, at, by).is_some_and(|held| held > rank)
                });
                if let (true, Some((header, _))) = (beaten, room.header(author, turn)) {
                    found.push(((author, turn), header.digest));
                }
            }
        }
        found
            .into_iter()
            .filter(|(key, _)| order.room.moves_mut().lose(*key))
            .map(|(_, digest)| digest)
            .collect()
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
        self.lend(|_, order| {
            for (table, row, units) in rows {
                let plain = units
                    .iter()
                    .find(|(unit, ..)| unit.is_empty())
                    .and_then(|(.., epoch)| *epoch);
                for (unit, marks, cells, epoch) in *units {
                    let epoch = plain.or(*epoch);
                    Self::landing(order, (table, row, unit), cells, marks.clone(), epoch);
                }
            }
        });
    }

    /// The page commit that carried the answer kept its landing on the row (stamped with the
    /// snapshot it was read at), the newest of the row's answers: where the store keeps a stamped
    /// one, it is what lands; one kept unstamped is replaced by this answer's.
    fn landing(
        order: &mut Order<'_, '_>,
        (table, row, unit): (&str, &str, &str),
        cells: &[(String, Option<Reference>)],
        marks: Marks,
        epoch: Option<Epoch>,
    ) {
        let kept = Read(&order.facts).landing(table, row, unit);
        let (ts, marks, cells, epoch) = match &kept {
            Some(kept) if kept.ts.is_some() => (
                kept.ts,
                kept.marks.clone(),
                kept.cells
                    .iter()
                    .map(|(name, source)| (name.clone(), source.map(|(reference, _)| reference)))
                    .collect::<Vec<_>>(),
                kept.epoch,
            ),
            _ => (None, marks, cells.to_vec(), epoch),
        };
        let own = !unit.is_empty();
        let cells: Vec<(String, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let source = source.map(|reference| {
                    let op = order
                        .facts
                        .cell((table, row, name), own, epoch, false)
                        .map_or_default(|cell| order.room.op(&reference, &cell));
                    (reference, op)
                });
                (name.clone(), source)
            })
            .collect();
        let minted: BTreeSet<String> = if own {
            BTreeSet::new()
        } else {
            cells
                .iter()
                .filter_map(|(_, source)| source.as_ref())
                .flat_map(|(reference, _)| Self::inserted(order, reference, table))
                .filter(|minted| minted != row)
                .collect()
        };
        let landing = UnitLanded {
            ts,
            marks,
            cells,
            minted: minted.into_iter().collect(),
            epoch,
        };
        if kept.as_ref() != Some(&landing) {
            order.facts.land((table, row, unit), landing.encode());
        }
        // Each unit of a minted row the marks decide keeps them too: once its writes go, a frame
        // writing that row by its minted id reads them under its own name.
        for minted in &landing.minted {
            let Some(at) = order.facts.unit(table, minted, None, false) else {
                continue;
            };
            let units: BTreeSet<Option<u32>> = order
                .room
                .row_cells(at.table, &at.row)
                .map(|cell| cell.unit.field)
                .collect();
            for field in units {
                let unit = match field {
                    Some(field) => {
                        let Some(name) = order.facts.field(&CellKey {
                            unit: at.clone(),
                            field,
                            epoch: None,
                        }) else {
                            continue;
                        };
                        name
                    }
                    None => String::new(),
                };
                let decided = UnitLanded {
                    ts: None,
                    marks: landing.marks.clone(),
                    cells: Vec::new(),
                    minted: Vec::new(),
                    epoch: if unit.is_empty() { epoch } else { None },
                };
                order.facts.land((table, minted, &unit), decided.encode());
            }
        }
        Self::landed(order, (table, row, unit), &landing);
    }

    /// `landing` landed in the room order: its marks decide the frames they name at its unit, in
    /// every epoch of its row, and at every unit of the rows it minted, and its sources set the
    /// floors of its cells in the epoch it states, the row's plain unit's for a collaborative
    /// field (docs/spec/sync/peers.yaml, Departed).
    pub(super) fn landed(
        order: &mut Order<'_, '_>,
        (table, row, unit): (&str, &str, &str),
        landing: &UnitLanded,
    ) {
        let UnitLanded {
            marks,
            cells,
            minted,
            epoch,
            ..
        } = landing;
        let own = !unit.is_empty();
        let epoch = if own {
            Read(&order.facts).epoch(table, row)
        } else {
            *epoch
        };
        let Some(number) = order.facts.unit(table, row, own.then_some(unit), true) else {
            return;
        };
        let landed: Vec<(CellKey, Option<(Reference, u32)>)> = cells
            .iter()
            .filter_map(|(name, source)| {
                Some((
                    order.facts.cell((table, row, name), own, epoch, true)?,
                    *source,
                ))
            })
            .collect();
        for minted in minted {
            let Some(at) = order.facts.unit(table, minted, None, false) else {
                continue;
            };
            let units: BTreeSet<UnitKey> = order
                .room
                .row_cells(at.table, &at.row)
                .map(|cell| cell.unit.clone())
                .collect();
            for unit in units {
                order.room.land(&unit, &[], marks.clone());
            }
        }
        order.room.land(&number, &landed, marks.clone());
    }

    /// The rows of `table` the frame `reference` names inserted, by the id its author minted, where
    /// this end holds that frame.
    pub(super) fn inserted(
        order: &Order<'_, '_>,
        reference: &Reference,
        table: &str,
    ) -> Vec<String> {
        let Some((author, turn, cells)) = order.room.cells(reference) else {
            return Vec::new();
        };
        cells
            .iter()
            .enumerate()
            .filter_map(|(op, cell)| {
                let op = u32::try_from(op).ok()?;
                let stays = order.room.motion(author, turn, op) == Motion::Stay;
                let image = order.room.value(author, turn, op);
                if cell.unit.field.is_some() || !stays || !matches!(image, Some(Value::Object(_))) {
                    return None;
                }
                let (at, id, _) = order.facts.spell(&cell.unit)?;
                let field = order.facts.field(cell)?;
                (at == table && field.is_empty()).then_some(id)
            })
            .collect()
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
        let named = Projection::project((push, written, held), ours);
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
                let keyed = keyed(facts, header, &named);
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
                &mut Read(facts),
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

/// A frame's named writes keyed by the cells `facts` mints, each in the epoch it states, an
/// arrival's own writes of its row in the epoch the arrival opens (docs/spec/sync/peers.yaml,
/// Departed). None where a key was not minted, which fails the event.
pub(super) fn keyed(
    facts: &storage::room::Facts<'_, '_>,
    header: &Header,
    named: &[Named],
) -> Option<(Vec<Write>, Vec<(u32, Motion)>)> {
    let opened = Epoch {
        author: header.author,
        turn: header.turn,
        digest: header.digest,
    };
    let arrived: BTreeSet<(&str, &str)> = named
        .iter()
        .filter(|write| matches!(write.motion, Motion::Arrive(_)))
        .map(|write| (write.table.as_str(), write.row.as_str()))
        .collect();
    named
        .iter()
        .map(|write| {
            let epoch = if arrived.contains(&(write.table.as_str(), write.row.as_str())) {
                Some(opened)
            } else {
                write.epoch
            };
            Some(Write {
                cell: facts.cell(
                    (&write.table, &write.row, &write.field),
                    write.own,
                    epoch,
                    true,
                )?,
                effect: write.effect,
            })
        })
        .collect::<Option<Vec<Write>>>()
        .map(|writes| {
            let motions = named
                .iter()
                .enumerate()
                .filter(|(_, write)| write.motion != Motion::Stay)
                .filter_map(|(op, write)| Some((u32::try_from(op).ok()?, write.motion)))
                .collect();
            (writes, motions)
        })
}
