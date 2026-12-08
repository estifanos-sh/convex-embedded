//! What a room shows: the render of each row and field and the order of the records placed in it.

use super::cells::Rendered;
use super::moves::Decided;
use super::types::{Epoch, Motion, Named, Principal};
use super::wired::header_bytes;
use super::{Author, BTreeSet, Carries, Header, Op, Presence, Stream, Value, Write};
use storage::room::Change;

/// A write taken out of its cell since the last render: its key, whether its frame still stood
/// then (a landing decided it), and the collaborative value it set.
type Left = (Op, bool, Option<Value>);

impl Stream {
    /// A frame's named writes numbered here, each in the epoch it states; the values they set wait
    /// for the take that holds them with the frame's body.
    pub(super) fn admit(&mut self, header: &Header, named: &[Named]) -> Vec<Write> {
        if named.iter().any(|write| write.value.is_some()) {
            self.arriving.insert(
                (header.author, header.turn),
                named.iter().map(|write| write.value.clone()).collect(),
            );
        }
        self.moved.admit(&mut self.cells, self.me, header, named)
    }

    /// The rows whose render moved since this was last asked, and each row of `again`, by table
    /// and the id each frame names it by.
    pub fn rows(&mut self, again: &BTreeSet<(String, String)>) -> Vec<(String, String)> {
        let mut rows: BTreeSet<(String, String)> = again.clone();
        for cell in self.room.changed() {
            if let Some((table, row, ..)) = self.cells.names.get(&cell) {
                rows.insert((table.clone(), row.clone()));
            }
        }
        rows.into_iter().collect()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of each
    /// row whose render moved since this was last asked, and of each row of `again`
    /// ([`Self::rows`], [`Self::row_shown`]), every row's render made.
    pub fn shown(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str) -> bool,
    ) -> Vec<Rendered> {
        let shown = self
            .rows(again)
            .into_iter()
            .map(|(table, row)| {
                let cells = self.row_shown(&table, &row, switched(&table, &row));
                (table, row, cells)
            })
            .collect();
        self.rendered();
        shown
    }

    /// Every row's render that moved is made: what moves since is the next render's.
    pub fn rendered(&mut self) {
        self.room.rendered();
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of the row
    /// `(table, row)`, by the id its frames name it by: the row withheld where a departure stands
    /// in its epoch or two arrivals hold it out; else its own cell a standing insert or delete, or
    /// nothing; each plain field the value of the write standing there, whoever wrote it, or
    /// nothing; and each collaborative field the field-log rows other accounts' records stand
    /// placed with there, or a count the sum the standing records add (Ranked). A row `switched`,
    /// whose answer landed online, shows this device's own undecided writes alone.
    pub fn row_shown(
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
    /// Siblings), the store keeping those it filed before (Released); with the rows of the writes
    /// a verdict, a `Remove` or a conviction took out since; or, where none carries a row, the sum
    /// every standing write adds over the landed count (Exact). A field-log row of this end's own
    /// account is the store's already. A held field's cell, where its writes carry held records:
    /// the records every other device's writes placed there carry since its last render, this
    /// device's own account's other devices' among them, for a room row's writes place from room
    /// frames alone, each with its frame's room rank; and the records of the writes taken out
    /// since: those a landing's marks decided (`taken`), apart from those a verdict, a removal or
    /// a cut took back (`dropped`), which no chunks will hold. A record carries its writer's
    /// dictionary index where its author's view held one (Indexed). Each render reads the writes
    /// placed at the cell or taken out of it since its last ([`storage::room::Room::took`]), its
    /// values from the frames that hold them, and keeps no mirror of what the store filed: a cell
    /// whose last render reached no store offers every write standing there again.
    pub(super) fn field_shown(&mut self, cell: u32, switched: bool) -> storage::room::Shown {
        use storage::room::Shown;
        if switched {
            if let Some(shown) = self.held_switched(cell) {
                return shown;
            }
            let me = self.me;
            return Shown::Summed(self.room.summed(cell, &|author| author == me));
        }
        let (placed, left) = match self.room.took(cell) {
            Some(changes) => {
                let mut placed = Vec::new();
                let mut left: Vec<Left> = Vec::new();
                for (key, change) in changes {
                    match change {
                        Change::Placed => placed.push(key),
                        Change::Left { live, value } => left.push((key, live, value)),
                    }
                }
                (placed, left)
            }
            None => (self.room.writes(cell).collect(), Vec::new()),
        };
        let walked = placed.len() + left.len();
        self.counts.rendered += u64::try_from(walked).unwrap_or(u64::MAX);
        let moved: Vec<Carries> = placed
            .iter()
            .map(|key| self.carries(key))
            .chain(
                left.iter()
                    .map(|(key, _, value)| self.carrying(key, value.as_ref())),
            )
            .collect();
        let standing = || {
            self.room
                .writes(cell)
                .map(|key| self.carries(&key))
                .find(|carries| carries.held || carries.row)
        };
        let carries = moved
            .iter()
            .find(|carries| carries.held || carries.row)
            .copied()
            .or_else(standing)
            .unwrap_or_default();
        if carries.held {
            return self.held_shown(&placed, &left);
        }
        let me = self.me.account;
        let row = |key: &Op| match self.payload(key.0, key.1, key.2) {
            Some(Value::Bytes(row)) => Some(row.clone()),
            _ => None,
        };
        if carries.row {
            Shown::Logged {
                rows: placed
                    .iter()
                    .filter(|(author, ..)| author.account != me)
                    .filter_map(row)
                    .collect(),
                taken: left
                    .iter()
                    .filter(|((author, ..), live, _)| author.account != me && !*live)
                    .filter_map(|(_, _, value)| match value {
                        Some(Value::Bytes(row)) => Some(row.clone()),
                        _ => None,
                    })
                    .collect(),
            }
        } else {
            Shown::Summed(self.room.summed(cell, &|_| true))
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released: a held field's cell, given the writes placed
    /// there since its last render and those taken out ([`Self::field_shown`]).
    pub(super) fn held_shown(&self, placed: &[Op], left: &[Left]) -> storage::room::Shown {
        let me = self.me;
        let placed_records = placed
            .iter()
            .filter(|(author, ..)| *author != me)
            .filter_map(|key| {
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
        for (_, live, value) in left.iter().filter(|((author, ..), ..)| *author != me) {
            if let Some((writer, counter, ..)) = Self::record_of(value.as_ref()) {
                if *live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: placed_records,
            taken,
            dropped,
        }
    }

    /// A held field's cell rendered for a row an answer `switched`: every other device's record
    /// standing there leaves, and its next render offers what then stands; none for a cell
    /// whose writes carry no held record of another device.
    pub(super) fn held_switched(&mut self, cell: u32) -> Option<storage::room::Shown> {
        let me = self.me;
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (key, change) in self.room.took(cell).into_iter().flatten() {
            if let (Change::Left { live, value }, true) = (change, key.0 != me)
                && let Some((writer, counter, ..)) = Self::record_of(value.as_ref())
            {
                if live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        for key in self.room.writes(cell).filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = self.record(&key) {
                taken.push((writer, counter));
            }
        }
        if taken.is_empty() && dropped.is_empty() {
            return None;
        }
        self.counts.rendered += u64::try_from(taken.len() + dropped.len()).unwrap_or(u64::MAX);
        self.room.unoffer(cell);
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
        Self::record_of(self.payload(key.0, key.1, key.2))
    }

    /// The held record `value` is: its writer, counter, rows and writer's dictionary index.
    pub(super) fn record_of(
        value: Option<&Value>,
    ) -> Option<(sequence::Writer, i64, &Vec<u8>, Option<u32>)> {
        let Some(Value::Array(record)) = value else {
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
        self.carrying(key, self.payload(key.0, key.1, key.2))
    }

    /// What the write `key`, setting `value`, carries.
    pub(super) fn carrying(&self, key: &Op, value: Option<&Value>) -> Carries {
        Carries {
            held: key.0 != self.me && Self::record_of(value).is_some(),
            row: key.0.account != self.me.account && matches!(value, Some(Value::Bytes(_))),
        }
    }

    /// What `author`'s frame at `turn` writes at its op `op`, where this end holds its body.
    pub(super) fn payload(&self, author: Author, turn: u32, op: u32) -> Option<&Value> {
        self.room.value(author, turn, op)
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
                let own = self.cells.names.get(cell)?.3;
                Some((field.clone(), *cell, own))
            })
    }

    /// docs/spec/sync/peers.yaml, Released: the render [`Self::row_shown`] gave the row
    /// `(table, row)` reached no store, which files no such row: its next render offers its
    /// collaborative cells' writes again.
    pub fn unshown(&mut self, table: &str, row: &str) {
        let cells: Vec<u32> = self
            .cells
            .numbers
            .range((table.to_owned(), row.to_owned(), String::new(), None)..)
            .take_while(|((at, id, _, _), _)| at == table && id == row)
            .filter(|(_, (_, cell))| self.cells.names.get(cell).is_some_and(|name| name.3))
            .map(|(_, (_, cell))| *cell)
            .collect();
        for cell in cells {
            self.room.unoffer(cell);
        }
    }

    /// How many cell and fold unit names this end holds.
    #[must_use]
    pub fn names(&self) -> usize {
        self.cells.resident()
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

    /// This end's number of the cell `(table, row, field)` in the epoch the row stands in here,
    /// none where it holds nothing there.
    #[must_use]
    pub fn cell(&self, table: &str, row: &str, field: &str) -> Option<u32> {
        let Presence::Here(epoch) = self.presence(table, row) else {
            return None;
        };
        self.cells.number(table, row, field, epoch)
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
    /// withheld. The decided moves stand as the row's record keeps them, which the event that
    /// names the row read.
    pub(super) fn stands(&self, table: &str, row: &str) -> (Presence, Option<Epoch>) {
        let key = (table.to_owned(), row.to_owned());
        let moves = self.moved.rows.get(&key);
        let decided = self.moved.decided.get(&key).and_then(Option::as_ref);
        if moves.is_none() && decided.is_none() {
            return (Presence::Here(None), None);
        }
        let departed = |epoch: Option<Epoch>| {
            decided.is_some_and(|decided| decided.departed(epoch))
                || moves.is_some_and(|moves| {
                    moves.departures.iter().any(|((author, turn), (left, _))| {
                        *left == epoch && self.room.live(*author, *turn)
                    })
                })
        };
        let withdrawn = |epoch: &Epoch| {
            decided.is_some_and(|decided| decided.withdrew(&epoch.digest, epoch.author))
                || moves.is_some_and(|moves| {
                    moves
                        .withdrawn
                        .get(&epoch.digest)
                        .is_some_and(|by| by.contains(&epoch.author))
                })
        };
        let mut arrived = decided.is_some_and(Decided::arrived);
        let mut open: Vec<(bool, Option<sequence::room::Rank>, Epoch)> = Vec::new();
        for (epoch, rank) in decided.iter().flat_map(|decided| &decided.open) {
            if withdrawn(epoch) {
                continue;
            }
            arrived = true;
            if !departed(Some(*epoch)) {
                open.push((true, Some(*rank), *epoch));
            }
        }
        for ((author, turn), (epoch, _, unit)) in moves.iter().flat_map(|moves| &moves.arrivals) {
            if withdrawn(epoch) || !self.room.live(*author, *turn) {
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
    /// cell of it, or a move named it, undecided or decided (as the row's record keeps it, which
    /// the event that names the row read).
    #[must_use]
    pub fn holds(&self, table: &str, row: &str) -> bool {
        let key = (table.to_owned(), row.to_owned());
        self.moved.rows.contains_key(&key)
            || self.moved.decided.get(&key).is_some_and(Option::is_some)
            || self
                .cells
                .units
                .range((table.to_owned(), row.to_owned(), None, None)..)
                .next()
                .is_some_and(|((held, at, _, _), _)| held == table && at == row)
    }
}

/// docs/spec/sync/peers.yaml, Projected: whether the row a render of `cells` reaches is the
/// room's, as `ours` answers given the row's value: the row the store holds (`stored`) decides,
/// and the image a standing insert carries only for a row the store holds none of, so no member's
/// frame names another room's row as its own.
pub fn projected(
    cells: &[(String, storage::room::Shown)],
    stored: Option<&Value>,
    ours: &dyn Fn(Option<&Value>) -> bool,
) -> bool {
    let inserted = || {
        cells.iter().find_map(|(field, shown)| match shown {
            storage::room::Shown::Value(Some(image)) if field.is_empty() => Some(image),
            _ => None,
        })
    };
    ours(stored.or_else(inserted))
}
