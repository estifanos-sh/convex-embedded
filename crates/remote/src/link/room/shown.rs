//! What a room shows: the render of each row and field and the order of the records placed in it.

use super::cells::Rendered;
use super::types::{Epoch, Motion, Named, Principal};
use super::wired::header_bytes;
use super::{Author, BTreeSet, Carries, Header, Op, Presence, Stream, Value, Write};

impl Stream {
    /// A frame's named writes numbered here, each in the epoch it states, and the values they set
    /// kept for the renders and relays that read them.
    pub(super) fn admit(&mut self, header: &Header, named: &[Named]) -> Vec<Write> {
        if named.iter().any(|write| write.value.is_some()) {
            self.values.insert(
                (header.author, header.turn),
                named.iter().map(|write| write.value.clone()).collect(),
            );
        }
        self.moved.admit(&mut self.cells, self.me, header, named)
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of each
    /// row whose render moved since this was last asked, and of each row of `again`, by the id
    /// each frame names it by: the row withheld where a departure stands in its epoch or two
    /// arrivals hold it out; else its own cell a standing insert or delete, or nothing; each plain
    /// field the value of the write standing there, whoever wrote it, or nothing; and each
    /// collaborative field the field-log rows other accounts' records stand placed with there, or a
    /// count the sum the standing records add (Ranked). A row `switched` answers for, whose answer
    /// landed online, shows this device's own undecided writes alone.
    pub fn shown(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str) -> bool,
    ) -> Vec<Rendered> {
        let mut rows: BTreeSet<(String, String)> = again.clone();
        for cell in self.room.changed() {
            if let Some((table, row, ..)) = usize::try_from(cell)
                .ok()
                .and_then(|cell| self.cells.names.get(cell))
            {
                rows.insert((table.clone(), row.clone()));
            }
        }
        rows.into_iter()
            .map(|(table, row)| {
                let cells = self.row_shown(&table, &row, switched(&table, &row));
                (table, row, cells)
            })
            .collect()
    }

    pub(super) fn row_shown(
        &mut self,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Vec<(String, storage::room::Shown)> {
        use storage::room::Shown;
        let (presence, epoch) = self.stands(table, row);
        if !matches!(presence, Presence::Here(_)) {
            let shown = if switched {
                Shown::Landed
            } else {
                Shown::Withheld
            };
            return vec![(String::new(), shown)];
        }
        let me = self.me;
        let mut shown = Vec::new();
        let cells: Vec<(String, u32, bool)> = self.named_cells(table, row, epoch).collect();
        for (field, cell, own) in cells {
            if own {
                let at = self.field_shown(cell, switched);
                shown.push((field, at));
                continue;
            }
            let standing = if switched {
                self.room.standing(cell, &|author| author == me)
            } else {
                self.room.render(cell).standing
            };
            let at = match standing {
                None => Shown::Landed,
                Some((author, turn, op)) => {
                    let moved = self
                        .moved
                        .motions
                        .get(&(author, turn, cell))
                        .is_some_and(|motion| *motion != Motion::Stay);
                    let value = self.payload(author, turn, op).cloned();
                    match (field.is_empty(), moved, value) {
                        (true, true, _) => Shown::Landed,
                        (true, false, Some(image)) => Shown::Value(Some(image)),
                        (true, false, None) => Shown::Deleted,
                        (false, _, value) => Shown::Value(value),
                    }
                }
            };
            shown.push((field, at));
        }
        shown
    }

    /// A collaborative field's cell: the field-log rows of other accounts' writes placed there
    /// since its last render, folded together whatever their rank (fields/conflicts.yaml,
    /// Siblings), the store keeping those it offered before (Released); with the rows its last
    /// render offered that a verdict, a `Remove` or a conviction took back since; or,
    /// where none carries a row, the sum every standing write adds over the landed count
    /// (Exact). A field-log row of this end's own account is the store's already. A held field's
    /// cell, where its writes carry held records: the records every other device's writes placed
    /// there carry since its last render, this device's own account's other devices' among them,
    /// for a room row's writes place from room frames alone, each with its frame's room rank, the
    /// store keeping those it took before in the field it reopens them with; and the records of
    /// the writes its last render offered that left since: those a landing's marks decided or held
    /// out of a row an answer `switched`, which folds only this device's own (Released), apart
    /// from those a verdict, a removal or a cut took back, which no chunks will hold. A record
    /// carries its writer's dictionary index where its author's view held one (Indexed). Each
    /// render reads the writes placed at the cell or taken out of it since its last
    /// ([`storage::room::Room::since`]), never every write standing there.
    pub(super) fn field_shown(&mut self, cell: u32, switched: bool) -> storage::room::Shown {
        use storage::room::Shown;
        if switched {
            if let Some(shown) = self.held_switched(cell) {
                return shown;
            }
            let me = self.me;
            return Shown::Summed(self.room.summed(cell, &|author| author == me));
        }
        let (placed, left) = match self.room.since(cell) {
            Some(fresh) => {
                let (placed, left): (Vec<_>, Vec<_>) = fresh.into_iter().partition(|(_, at)| *at);
                (
                    placed.into_iter().map(|(key, _)| key).collect::<Vec<Op>>(),
                    left.into_iter().map(|(key, _)| key).collect::<Vec<Op>>(),
                )
            }
            None => (self.room.writes(cell).collect(), Vec::new()),
        };
        let (held, logs) = self
            .logged
            .get(&cell)
            .map_or((false, false), |logged| (logged.held > 0, logged.rows > 0));
        let carried: Vec<(Op, Carries)> =
            placed.iter().map(|key| (*key, self.carries(key))).collect();
        if held || carried.iter().any(|(_, carries)| carries.held) {
            return self.held_shown(cell, &carried, &left);
        }
        let logs = logs || carried.iter().any(|(_, carries)| carries.row);
        let me = self.me.account;
        let row = |key: &Op| match self.payload(key.0, key.1, key.2) {
            Some(Value::Bytes(row)) => Some(row.clone()),
            _ => None,
        };
        let shown = if logs {
            Shown::Logged {
                rows: placed
                    .iter()
                    .filter(|(author, ..)| author.account != me)
                    .filter_map(row)
                    .collect(),
                taken: left
                    .iter()
                    .filter(|(author, turn, _)| {
                        author.account != me && !self.room.live(*author, *turn)
                    })
                    .filter_map(row)
                    .collect(),
            }
        } else {
            Shown::Summed(self.room.summed(cell, &|_| true))
        };
        self.relog(cell, carried, &left);
        shown
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released: a held field's cell, given the writes placed
    /// there since its last render and those taken out ([`Self::field_shown`]).
    pub(super) fn held_shown(
        &mut self,
        cell: u32,
        placed: &[(Op, Carries)],
        left: &[Op],
    ) -> storage::room::Shown {
        let me = self.me;
        let placed_records = placed
            .iter()
            .filter(|((author, ..), _)| *author != me)
            .filter_map(|(key, _)| {
                let (writer, counter, rows, index) = self.record(key)?;
                Some(storage::room::Placed {
                    writer,
                    counter,
                    rank: self.rank(key.0, key.1, 0)?,
                    rows: rows.clone(),
                    index,
                })
            })
            .collect();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for key in left.iter().filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = self.record(key) {
                if self.room.live(key.0, key.1) {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        self.relog(cell, placed.to_vec(), left);
        storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: placed_records,
            taken,
            dropped,
        }
    }

    /// A held field's cell rendered for a row an answer `switched`: every record its last render
    /// offered leaves, and its next render offers what then stands; none for any other cell.
    pub(super) fn held_switched(&mut self, cell: u32) -> Option<storage::room::Shown> {
        let me = self.me;
        let logged = self.logged.get(&cell).filter(|logged| logged.held > 0)?;
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for key in logged.writes.keys().filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = self.record(key) {
                if self.room.live(key.0, key.1) {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        self.unlog(cell);
        Some(storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: Vec::new(),
            taken,
            dropped,
        })
    }

    /// The held record a write carries: its writer, counter, rows and writer's dictionary index.
    pub(super) fn record(
        &self,
        key: &Op,
    ) -> Option<(sequence::Writer, i64, &Vec<u8>, Option<u32>)> {
        let Some(Value::Array(record)) = self.payload(key.0, key.1, key.2) else {
            return None;
        };
        let (writer, counter, rows, index) = match record.as_slice() {
            [
                Value::Bytes(writer),
                Value::Int64(counter),
                Value::Bytes(rows),
            ] => (writer, counter, rows, None),
            [
                Value::Bytes(writer),
                Value::Int64(counter),
                Value::Bytes(rows),
                Value::Int64(index),
            ] => (writer, counter, rows, Some(u32::try_from(*index).ok()?)),
            _ => return None,
        };
        Some((
            sequence::Writer(<[u8; sequence::WRITER]>::try_from(writer.as_slice()).ok()?),
            *counter,
            rows,
            index,
        ))
    }

    /// Whether a write carries another device's held record and another account's field-log row.
    pub(super) fn carries(&self, key: &Op) -> Carries {
        Carries {
            held: key.0 != self.me && self.record(key).is_some(),
            row: key.0.account != self.me.account
                && matches!(self.payload(key.0, key.1, key.2), Some(Value::Bytes(_))),
        }
    }

    /// `cell`'s render took in `placed` and let `left` go: each record its renders no longer
    /// offer anywhere, once pruned, lets its values go.
    pub(super) fn relog(&mut self, cell: u32, placed: Vec<(Op, Carries)>, left: &[Op]) {
        let walked = placed.len() + left.len();
        self.counts.rendered += u64::try_from(walked).unwrap_or(u64::MAX);
        let logged = self.logged.entry(cell).or_default();
        for (key, carries) in placed {
            if logged.writes.insert(key, carries).is_none() {
                logged.held += usize::from(carries.held);
                logged.rows += usize::from(carries.row);
                *self.offered.entry((key.0, key.1)).or_default() += 1;
            }
        }
        let mut gone = Vec::new();
        for key in left {
            if let Some(carries) = logged.writes.remove(key) {
                logged.held -= usize::from(carries.held);
                logged.rows -= usize::from(carries.row);
                gone.push((key.0, key.1));
            }
        }
        for record in gone {
            self.unoffer(record);
        }
    }

    /// `cell`'s writes leave its log, and its next render offers what then stands.
    pub(super) fn unlog(&mut self, cell: u32) {
        self.room.untrack(cell);
        let Some(logged) = self.logged.remove(&cell) else {
            return;
        };
        self.counts.rendered += u64::try_from(logged.writes.len()).unwrap_or(u64::MAX);
        for (author, turn, _) in logged.writes.keys() {
            self.unoffer((*author, *turn));
        }
    }

    /// One write of `record` is offered no more: a pruned frame no cell offers lets its values go.
    pub(super) fn unoffer(&mut self, record: (Author, u32)) {
        let left = self
            .offered
            .get(&record)
            .map_or_default(|count| count.saturating_sub(1));
        if left > 0 {
            self.offered.insert(record, left);
            return;
        }
        self.offered.remove(&record);
        if self.spent.remove(&record) {
            self.values.remove(&record);
        }
    }

    /// What `author`'s frame at `turn` writes at its op `op`, where this end holds it.
    pub(super) fn payload(&self, author: Author, turn: u32, op: u32) -> Option<&Value> {
        self.values
            .get(&(author, turn))
            .and_then(|values| values.get(usize::try_from(op).ok()?))
            .and_then(Option::as_ref)
    }

    /// The cells of the row `(table, row)` this end numbered in `epoch`, its own cell among them,
    /// each by its field and whether it is a collaborative field's own.
    pub(super) fn named_cells(
        &self,
        table: &str,
        row: &str,
        epoch: Option<Epoch>,
    ) -> impl Iterator<Item = (String, u32, bool)> + '_ {
        let (table, row) = (table.to_owned(), row.to_owned());
        self.cells
            .numbers
            .range((table.clone(), row.clone(), String::new(), None)..)
            .take_while(move |((at, id, _, _), _)| *at == table && *id == row)
            .filter(move |((_, _, _, at), _)| *at == epoch)
            .filter_map(|((_, _, field, _), (_, cell))| {
                let own = self.cells.names.get(usize::try_from(*cell).ok()?)?.3;
                Some((field.clone(), *cell, own))
            })
    }

    /// docs/spec/sync/peers.yaml, Released: the render [`Self::shown`] gave the row `(table, row)`
    /// reached no store, which files no such row: its next render offers its cells' writes again.
    pub fn unshown(&mut self, table: &str, row: &str) {
        let cells: Vec<u32> = self
            .cells
            .numbers
            .range((table.to_owned(), row.to_owned(), String::new(), None)..)
            .take_while(|((at, id, _, _), _)| at == table && id == row)
            .map(|(_, (_, cell))| *cell)
            .collect();
        for cell in cells {
            if self.logged.contains_key(&cell) {
                self.unlog(cell);
            }
        }
    }

    /// The room's id: its audience row's.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/sync/peers.yaml, Carried: the signed header's bytes and signature of the frame
    /// projecting another device's record `principal` of this end's account, which a carried push
    /// sends as its frame (`y`); none where this end holds none.
    #[must_use]
    pub fn carried(&self, principal: Principal) -> Option<(Vec<u8>, [u8; 64])> {
        self.room
            .principal(&principal.writer, principal.counter)
            .map(|(header, signature)| (header_bytes(header), *signature))
    }

    /// What the cell `(table, row, field)` renders over its landed content, none where this end
    /// never numbered it.
    #[must_use]
    pub fn render(&self, table: &str, row: &str, field: &str) -> Option<storage::room::Rendered> {
        let Presence::Here(epoch) = self.presence(table, row) else {
            return None;
        };
        let cell = self.cells.number(table, row, field, epoch)?;
        Some(self.room.render(cell))
    }

    pub(super) fn rank(&self, author: Author, turn: u32, op: u32) -> Option<sequence::room::Rank> {
        self.room
            .header(author, turn)
            .map(|(header, _)| header.rank(op))
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room, and
    /// the epoch this end's writes of it state. Its arrivals that stand, none withdrawn by its own
    /// author, are its epochs; one a standing departure left is closed. Two open and undecided at
    /// the row's unit hold it out; else the undecided one, or the greatest decided one, is its
    /// epoch; a row every arrival of which departed, or that never arrived and departed, is
    /// withheld.
    pub(super) fn stands(&self, table: &str, row: &str) -> (Presence, Option<Epoch>) {
        let Some(moves) = self.moved.rows.get(&(table.to_owned(), row.to_owned())) else {
            return (Presence::Here(None), None);
        };
        let departed = |epoch: Option<Epoch>| {
            moves
                .departures
                .iter()
                .any(|((author, turn), (left, _))| *left == epoch && self.room.live(*author, *turn))
        };
        let mut arrived = false;
        let mut open: Vec<(bool, Option<sequence::room::Rank>, Epoch)> = Vec::new();
        for ((author, turn), (epoch, _, unit)) in &moves.arrivals {
            let withdrawn = moves
                .withdrawn
                .get(&epoch.digest)
                .is_some_and(|by| by.contains(author));
            if withdrawn || !self.room.live(*author, *turn) {
                continue;
            }
            arrived = true;
            if departed(Some(*epoch)) {
                continue;
            }
            open.push((
                self.room.decided(*unit, *author, *turn),
                self.rank(*author, *turn, 0),
                *epoch,
            ));
        }
        let undecided: Vec<&(bool, Option<sequence::room::Rank>, Epoch)> =
            open.iter().filter(|(decided, ..)| !decided).collect();
        match undecided[..] {
            [(_, _, epoch)] => (Presence::Here(Some(*epoch)), Some(*epoch)),
            [_, _, ..] => {
                let newest = undecided.iter().max_by_key(|(_, rank, _)| *rank);
                (Presence::HeldOut, newest.map(|(_, _, epoch)| *epoch))
            }
            [] => match open.iter().max_by_key(|(_, rank, _)| *rank) {
                Some((_, _, epoch)) => (Presence::Here(Some(*epoch)), Some(*epoch)),
                None if arrived || departed(None) => (Presence::Departed, None),
                None => (Presence::Here(None), None),
            },
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room.
    #[must_use]
    pub fn presence(&self, table: &str, row: &str) -> Presence {
        self.stands(table, row).0
    }

    /// Whether this end met the row `(table, row)` in this room: a frame or a landing numbered a
    /// cell of it, or a move named it.
    #[must_use]
    pub fn holds(&self, table: &str, row: &str) -> bool {
        self.moved
            .rows
            .contains_key(&(table.to_owned(), row.to_owned()))
            || self
                .cells
                .units
                .range((table.to_owned(), row.to_owned(), None, None)..)
                .next()
                .is_some_and(|((held, at, _, _), _)| held == table && at == row)
    }
}
