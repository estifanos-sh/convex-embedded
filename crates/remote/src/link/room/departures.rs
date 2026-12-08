//! Rows leaving and arriving, and the landing of a fold unit's answer.

use super::cells::Record;
use super::types::{Epoch, Motion, Named, Principal};
use super::wired::{Landing, body, digest, header_bytes};
use super::{
    BTreeMap, BTreeSet, Digest, Effect, Frame, Header, Image, Marks, Presence, Push, Reference,
    Stream, Value, Write,
};

impl Stream {
    /// docs/spec/sync/peers.yaml, Departed: the departure of the row `(table, row)` from this room,
    /// its id alone, stating the epoch it leaves; none where the row is not here.
    #[must_use]
    pub fn departure(&self, table: &str, row: &str) -> Option<Named> {
        let Presence::Here(epoch) = self.presence(table, row) else {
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
    #[must_use]
    pub fn departures(
        &self,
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
                } if !ours(table, row_id, Some(value)) && self.holds(table, row_id) => {
                    self.departure(table, row_id)
                }
                Image::Value { .. } | Image::Deleted { .. } => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: `named`, a record's projection into this room, made
    /// the arrival of each row it writes that the record's departures, by row and digest, moved
    /// out of another room and that this end does not hold here.
    pub fn arrivals(
        &self,
        departed: &BTreeMap<(String, String), [u8; 32]>,
        named: &mut Vec<Named>,
    ) {
        let arrived: Vec<(String, String, [u8; 32])> = departed
            .iter()
            .filter(|((table, row), _)| {
                (!self.holds(table, row) || self.presence(table, row) == Presence::Departed)
                    && named
                        .iter()
                        .any(|write| write.table == *table && write.row == *row)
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
    pub(super) fn stated(&self, named: &[Named]) -> Vec<Named> {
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
                    stated.epoch = self.stands(&write.table, &write.row).1;
                }
                stated
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's own undecided departures a standing
    /// departure of the same epoch outranks, undecided or decided, each once, whose arrivals
    /// elsewhere it withdraws; only rows whose departures moved since the last read are judged,
    /// their decided records read ([`Self::recall`]).
    pub fn lost(&mut self) -> Vec<[u8; 32]> {
        let mut lost = Vec::new();
        for row in std::mem::take(&mut self.moved.contested) {
            let Some(moves) = self.moved.rows.get(&row) else {
                continue;
            };
            let decided = self.moved.decided.get(&row).and_then(Option::as_ref);
            for ((author, turn), (left, op)) in &moves.departures {
                if *author != self.me || !self.room.live(*author, *turn) {
                    continue;
                }
                let Some(rank) = self.rank(*author, *turn, *op) else {
                    continue;
                };
                let beaten = moves.departures.iter().any(|((other, at), (epoch, by))| {
                    epoch == left
                        && self.room.live(*other, *at)
                        && self.rank(*other, *at, *by).is_some_and(|held| held > rank)
                }) || decided.is_some_and(|decided| {
                    decided
                        .left
                        .iter()
                        .any(|(epoch, held, _)| epoch == left && *held > rank)
                });
                let Some((header, _)) = self.room.header(*author, *turn) else {
                    continue;
                };
                if beaten && self.moved.lost.insert((*author, *turn)) {
                    lost.push(header.digest);
                }
            }
        }
        lost
    }

    /// docs/spec/sync/peers.yaml, Departed: this end's verdict withdrawing its own arrival that
    /// names the lost departure `departure`, framed and sent; none where it holds no such arrival
    /// or writes no frame.
    pub fn withdraw(
        &mut self,
        departure: &[u8; 32],
        sign: &mut dyn FnMut(&Digest) -> [u8; 64],
    ) -> Option<Frame> {
        let (table, row, epoch) = self.moved.own.get(departure).cloned()?;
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
    /// carried, landed whole and kept with the room's frames, unless it repeats the unit's last
    /// landing, which then moves nothing: `unit` names its plain fields (empty) or one
    /// collaborative field, `cells` each cell's name and source, `marks` the unit's marks. A cell
    /// this end never numbered
    /// is numbered here, so a write reaching it later ranks against its floor; a source's op index is
    /// its write's place in the frame this end holds, the first where it holds none, whose turn the
    /// marks decide. A source whose frame inserted the row under the id its author minted names the
    /// row's hosted id landing (Released): the marks decide that frame's writes at every unit of
    /// the minted row too, so the row its insert brought goes as the hosted one lands, never
    /// showing twice.
    pub fn land(
        &mut self,
        table: &str,
        row: &str,
        unit: &str,
        cells: &[(String, Option<Reference>)],
        marks: Marks,
    ) {
        let own = !unit.is_empty();
        let epoch = self.stands(table, row).1;
        let number = self.cells.unit(table, row, own.then_some(unit), epoch);
        let mut numbered = Vec::with_capacity(cells.len());
        let cells: Vec<(String, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| {
                let (_, cell) = self.cells.cell(table, row, name, own, epoch);
                let source = source.map(|reference| (reference, self.room.op(&reference, cell)));
                numbered.push((cell, source));
                (name.clone(), source)
            })
            .collect();
        let minted: BTreeSet<String> = if own {
            BTreeSet::new()
        } else {
            cells
                .iter()
                .filter_map(|(_, source)| source.as_ref())
                .flat_map(|(reference, _)| self.inserted(reference, table))
                .filter(|minted| minted != row)
                .collect()
        };
        if minted.is_empty() && self.room.repeats(number, &numbered, &marks) {
            return;
        }
        let landing = Landing {
            table: table.to_owned(),
            row: row.to_owned(),
            unit: unit.to_owned(),
            marks,
            cells,
            minted: minted.into_iter().collect(),
            epoch,
        };
        self.kept.landings.push(storage::room::Landed {
            table: table.to_owned(),
            row: row.to_owned(),
            unit: unit.to_owned(),
            entry: landing.encode(),
        });
        // Each unit of a minted row the marks decide keeps them too: once it goes, a frame
        // writing that row by its minted id recalls them under its own name.
        for minted in &landing.minted {
            let units: Vec<(Option<String>, Option<Epoch>)> = self
                .cells
                .units
                .range((table.to_owned(), minted.clone(), None, None)..)
                .take_while(|((at, id, _, _), _)| at == table && id == minted)
                .map(|((_, _, field, epoch), _)| (field.clone(), *epoch))
                .collect();
            for (field, epoch) in units {
                let unit = field.unwrap_or_default();
                let decided = Landing {
                    table: table.to_owned(),
                    row: minted.clone(),
                    unit: unit.clone(),
                    marks: landing.marks.clone(),
                    cells: Vec::new(),
                    minted: Vec::new(),
                    epoch,
                };
                self.kept.landings.push(storage::room::Landed {
                    table: table.to_owned(),
                    row: minted.clone(),
                    unit,
                    entry: decided.encode(),
                });
            }
        }
        self.landed(&landing);
    }

    /// `landing` landed in the room order: its marks decide the frames they name at every unit
    /// of its row and of the rows it minted, and its sources set its cells' floors.
    pub(super) fn landed(&mut self, landing: &Landing) {
        let Landing {
            table,
            row,
            unit,
            marks,
            cells,
            minted,
            epoch,
        } = landing;
        let own = !unit.is_empty();
        let epoch = *epoch;
        let number = self
            .cells
            .unit(table, row, own.then_some(unit.as_str()), epoch);
        let landed: Vec<(u32, Option<(Reference, u32)>)> = cells
            .iter()
            .map(|(name, source)| (self.cells.cell(table, row, name, own, epoch).1, *source))
            .collect();
        for minted in minted {
            let units: Vec<u32> = self
                .cells
                .units
                .range((table.clone(), minted.clone(), None, None)..)
                .take_while(|((at, id, _, _), _)| at == table && id == minted)
                .map(|(_, unit)| *unit)
                .collect();
            for unit in units {
                self.room.land(unit, &[], marks.clone());
            }
        }
        // docs/spec/sync/peers.yaml, Departed: an end that never held the arrival that opened
        // the row's epoch lands under the epoch it stands in, so the marks decide the frames it
        // holds stating another epoch of the row too, which no landing names otherwise.
        let field = own.then(|| unit.clone());
        let others: Vec<u32> = self
            .cells
            .units
            .range((table.clone(), row.clone(), field.clone(), None)..)
            .take_while(|((at, id, named, _), _)| at == table && id == row && *named == field)
            .filter(|((.., held), _)| *held != epoch)
            .map(|(_, unit)| *unit)
            .collect();
        for other in others {
            self.room.land(other, &[], marks.clone());
        }
        self.room.land(number, &landed, marks.clone());
    }

    /// The rows of `table` the frame `reference` names inserted, by the id its author minted, where
    /// this end holds that frame.
    pub(super) fn inserted(&self, reference: &Reference, table: &str) -> Vec<String> {
        let Some((author, turn, cells)) = self.room.cells(reference) else {
            return Vec::new();
        };
        cells
            .iter()
            .enumerate()
            .filter_map(|(op, cell)| {
                let (at, id, field, ..) = self.cells.names.get(cell)?;
                let stays = self
                    .moved
                    .motions
                    .get(&(author, turn, *cell))
                    .is_none_or(|motion| *motion == Motion::Stay);
                let image = self.payload(author, turn, u32::try_from(op).ok()?);
                (at == table
                    && field.is_empty()
                    && stays
                    && matches!(image, Some(Value::Object(_))))
                .then(|| id.clone())
            })
            .collect()
    }

    /// `named` numbered as this end numbers cells, a cell met first numbered now: a harness
    /// that writes and takes by number names its cells in its own order first.
    pub fn number(&mut self, named: &[Named]) -> Vec<Write> {
        self.cells.numbered(named)
    }

    /// A record's writes to rows `ours` answers are this room's, by name
    /// (docs/spec/sync/peers.yaml, Projected): what its run wrote, `written`, never the rest of the
    /// row its after-image holds (Effects), so a value another account's write rendered into the
    /// store's row never goes as this end's own.
    #[must_use]
    pub fn project(
        &self,
        (push, written, held): Record<'_>,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
    ) -> Vec<Named> {
        self.stated(&self.cells.project((push, written, held), ours))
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
        if self.silenced() {
            return None;
        }
        let named = self.stated(named);
        let body = body(&self.name, &named);
        let name = self.name.clone();
        let deletes: Vec<[u8; 32]> = self.deletes.keys().copied().collect();
        let (moved, cells, me) = (&mut self.moved, &mut self.cells, self.me);
        let frame = self.room.compose(
            &mut |header| {
                let values = named.iter().map(|write| write.value.clone()).collect();
                (moved.admit(cells, me, header, &named), values)
            },
            body,
            (principal.writer, principal.counter),
            deletes,
            &mut |header| {
                let digest = digest(&name, &header_bytes(header));
                (digest, sign(&digest))
            },
        );
        for ((op, write), name) in frame.writes.iter().enumerate().zip(&named) {
            if !name.own
                && !name.field.is_empty()
                && name.motion == Motion::Stay
                && write.effect == Effect::Reset
            {
                let op = u32::try_from(op).unwrap_or(u32::MAX);
                self.room
                    .own(write.cell, (frame.header.author, frame.header.turn, op));
            }
        }
        self.owe(principal);
        self.sent(&frame);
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
