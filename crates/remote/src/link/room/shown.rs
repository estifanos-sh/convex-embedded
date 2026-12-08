//! What a room shows: the render of each row and field and the order of the records placed in it.

use storage::room::{CellKey, Order, Room};

use super::cells::Rendered;
use super::persist::Read;
use super::types::{Motion, Principal};
use super::wired::header_bytes;
use super::{Author, BTreeSet, Carries, Epoch, Op, Presence, Stream, Value};
use storage::room::Change;

/// A write taken out of its cell since the last render: its key, whether its frame still stood
/// then (a landing decided it), and the collaborative value it set.
type Left = (Op, bool, Option<Value>);

/// The departures every presence visited, which the bench reads (review 1208-c's R-3).
#[cfg(feature = "counters")]
pub static STOOD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Stream {
    /// The rows whose render moved since the last render, and each row of `again`, by table and
    /// the id each frame names it by.
    pub(super) fn rows(
        order: &Order<'_, '_>,
        again: &BTreeSet<(String, String)>,
    ) -> Vec<(String, String)> {
        let mut rows: BTreeSet<(String, String)> = again.clone();
        let units: BTreeSet<&storage::room::UnitKey> =
            order.room.changed().map(|cell| &cell.unit).collect();
        for unit in units {
            if let Some((table, row, _)) = order.facts.spell(unit) {
                rows.insert((table, row));
            }
        }
        rows.into_iter().collect()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of each
    /// row whose render moved since the last render, and of each row of `again`
    /// ([`Self::row_shown`]), every row's render made, in one event.
    pub fn shown(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str) -> bool,
    ) -> Vec<Rendered> {
        self.lend(|stream, order| {
            let shown = Self::rows(order, again)
                .into_iter()
                .map(|(table, row)| {
                    let cells = stream.showing(order, &table, &row, switched(&table, &row));
                    (table, row, cells)
                })
                .collect();
            order.room.rendered();
            shown
        })
        .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed; docs/spec/storage/durability.md, Marker: the
    /// rows whose render moved since the last render and each row of `again` this room holds,
    /// rendered in one event with the decisions taken since the last render: every row the store files
    /// whose render `ours` answers is this room's ([`projected`]), given its table, the id the
    /// store files it under and its value, written into the rows the device's reads see, each told
    /// to `seen`. A row shows this device's own writes alone where `switched` answers so, given its
    /// table, that id and whether its answer switched it. Answers the rows that moved and the room
    /// records their held fields took and let go.
    ///
    /// # Errors
    /// The store's, or an earlier event's whose transaction dropped the order.
    pub fn render_rows(
        &mut self,
        again: &BTreeSet<(String, String)>,
        switched: &dyn Fn(&str, &str, bool) -> bool,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
        seen: &mut dyn FnMut(&storage::room::Render),
    ) -> Result<(Vec<(String, String)>, storage::Rendered), storage::StorageError> {
        let rendered = self.lend(|stream, order| {
            let again: BTreeSet<(String, String)> = again
                .iter()
                .filter(|(table, id)| stream.holding(order, table, id))
                .cloned()
                .collect();
            let rows = Self::rows(order, &again);
            let states = if rows.is_empty() {
                Vec::new()
            } else {
                order.facts.states(&rows).unwrap_or_default()
            };
            let mut renders = Vec::with_capacity(rows.len());
            for ((table, row), state) in rows.into_iter().zip(states) {
                let Some(state) = state else {
                    Self::unshowing(order, &table, &row);
                    continue;
                };
                let shown = switched(&table, &state.id, state.switched);
                let cells = stream.showing(order, &table, &row, shown);
                if !projected(&cells, state.image.as_ref(), &|value| {
                    ours(&table, &state.id, value)
                }) {
                    Self::unshowing(order, &table, &row);
                    continue;
                }
                let render = storage::room::Render {
                    table,
                    id: state.id,
                    cells,
                };
                seen(&render);
                renders.push(render);
            }
            order.room.rendered();
            let keep = stream.kept_in(order);
            order.facts.keep(&keep);
            order.facts.render(&renders).unwrap_or_default()
        });
        match (rendered, self.fault.take()) {
            (Some(rendered), None) => Ok(rendered),
            (_, Some(fault)) => Err(fault),
            (None, None) => Ok(Default::default()),
        }
    }

    /// Every row's render that moved is made: what moves since is the next render's.
    pub fn rendered(&mut self) {
        self.order(|room, _| room.rendered());
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of the row
    /// `(table, row)` ([`Self::showing`]).
    pub fn row_shown(
        &mut self,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Vec<(String, storage::room::Shown)> {
        self.lend(|stream, order| stream.showing(order, table, row, switched))
            .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed: what this room shows at the cells of the row
    /// `(table, row)`, by the id its frames name it by: the row withheld where a departure stands
    /// in its epoch or two arrivals hold it out; else its own cell a standing insert or delete, or
    /// nothing; each plain field the value of the write standing there, whoever wrote it, or
    /// nothing; and each collaborative field the field-log rows other accounts' records stand
    /// placed with there, or a count the sum the standing records add (Ranked). A row `switched`,
    /// whose answer landed online, shows this device's own undecided writes alone.
    pub(super) fn showing(
        &mut self,
        order: &mut Order<'_, '_>,
        table: &str,
        row: &str,
        switched: bool,
    ) -> Vec<(String, storage::room::Shown)> {
        use storage::room::Shown;
        let (presence, epoch) = self.stands(order, table, row);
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
        for (field, cell, own) in Self::named_cells(order, table, row, epoch) {
            if own {
                let at = self.field_shown(order, &cell, switched);
                shown.push((field, at));
                continue;
            }
            let standing = if switched {
                order.room.standing(&cell, &|author| author == me)
            } else {
                order.room.render(&cell).standing
            };
            let at = match standing {
                None => Shown::Landed,
                Some((author, turn, op)) => {
                    let moved = self
                        .moved
                        .motions
                        .get(&(author, turn, op))
                        .is_some_and(|(motion, _)| *motion != Motion::Stay);
                    let value = order.room.value(author, turn, op).cloned();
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
    pub(super) fn field_shown(
        &mut self,
        order: &mut Order<'_, '_>,
        cell: &CellKey,
        switched: bool,
    ) -> storage::room::Shown {
        use storage::room::Shown;
        if switched {
            if let Some(shown) = self.held_switched(order, cell) {
                return shown;
            }
            let me = self.me;
            return Shown::Summed(order.room.summed(cell, &|author| author == me));
        }
        let (placed, left) = match order.room.took(cell) {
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
            None => (order.room.writes(cell).collect(), Vec::new()),
        };
        let walked = placed.len() + left.len();
        self.counts.rendered += u64::try_from(walked).unwrap_or(u64::MAX);
        let room = &*order.room;
        let moved: Vec<Carries> = placed
            .iter()
            .map(|key| self.carries(room, key))
            .chain(
                left.iter()
                    .map(|(key, _, value)| self.carrying(key, value.as_ref())),
            )
            .collect();
        let standing = || {
            room.writes(cell)
                .map(|key| self.carries(room, &key))
                .find(|carries| carries.held || carries.row)
        };
        let carries = moved
            .iter()
            .find(|carries| carries.held || carries.row)
            .copied()
            .or_else(standing)
            .unwrap_or_default();
        if carries.held {
            return self.held_shown(room, &placed, &left);
        }
        let me = self.me.account;
        let row = |key: &Op| match room.value(key.0, key.1, key.2) {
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
            Shown::Summed(room.summed(cell, &|_| true))
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Released: a held field's cell, given the writes placed
    /// there since its last render and those taken out ([`Self::field_shown`]).
    pub(super) fn held_shown(
        &self,
        room: &storage::room::Room,
        placed: &[Op],
        left: &[Left],
    ) -> storage::room::Shown {
        let me = self.me;
        let placed_records = placed
            .iter()
            .filter(|(author, ..)| *author != me)
            .filter_map(|key| {
                let (writer, counter, rows, index) = Self::record(room, key)?;
                Some(storage::room::Placed {
                    writer,
                    counter,
                    rank: Self::rank(room, key.0, key.1, 0)?,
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
    pub(super) fn held_switched(
        &mut self,
        order: &mut Order<'_, '_>,
        cell: &CellKey,
    ) -> Option<storage::room::Shown> {
        let me = self.me;
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (key, change) in order.room.took(cell).into_iter().flatten() {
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
        for key in order.room.writes(cell).filter(|(author, ..)| *author != me) {
            if let Some((writer, counter, ..)) = Self::record(order.room, &key) {
                taken.push((writer, counter));
            }
        }
        if taken.is_empty() && dropped.is_empty() {
            return None;
        }
        self.counts.rendered += u64::try_from(taken.len() + dropped.len()).unwrap_or(u64::MAX);
        order.room.unoffer(cell);
        Some(storage::room::Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(&self.name),
            placed: Vec::new(),
            taken,
            dropped,
        })
    }

    /// The held record a write carries: its writer, counter, rows and writer's dictionary index.
    pub(super) fn record<'r>(
        room: &'r storage::room::Room,
        key: &Op,
    ) -> Option<(sequence::Writer, i64, &'r Vec<u8>, Option<u32>)> {
        Self::record_of(room.value(key.0, key.1, key.2))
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
    pub(super) fn carries(&self, room: &storage::room::Room, key: &Op) -> Carries {
        self.carrying(key, room.value(key.0, key.1, key.2))
    }

    /// What the write `key`, setting `value`, carries.
    pub(super) fn carrying(&self, key: &Op, value: Option<&Value>) -> Carries {
        Carries {
            held: key.0 != self.me && Self::record_of(value).is_some(),
            row: key.0.account != self.me.account && matches!(value, Some(Value::Bytes(_))),
        }
    }

    /// The cells of the row `(table, row)` in `epoch` a write stands at or whose render moved
    /// since the last render, its own cell among them, each by its field and whether it is a
    /// collaborative field's own.
    pub(super) fn named_cells(
        order: &Order<'_, '_>,
        table: &str,
        row: &str,
        epoch: Option<Epoch>,
    ) -> Vec<(String, CellKey, bool)> {
        let Some(unit) = order.facts.unit(table, row, None, false) else {
            return Vec::new();
        };
        let cells: BTreeSet<&CellKey> = order
            .room
            .row_cells(unit.table, &unit.row)
            .chain(order.room.row_changed(unit.table, &unit.row))
            .filter(|cell| cell.epoch() == epoch)
            .collect();
        cells
            .into_iter()
            .filter_map(|cell| {
                let field = order.facts.field(cell)?;
                Some((field, cell.clone(), cell.unit.field.is_some()))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Released: the render [`Self::row_shown`] gave the row
    /// `(table, row)` reached no store, which files no such row: its next render offers its
    /// collaborative cells' writes again.
    pub fn unshown(&mut self, table: &str, row: &str) {
        self.lend(|_, order| Self::unshowing(order, table, row));
    }

    pub(super) fn unshowing(order: &mut Order<'_, '_>, table: &str, row: &str) {
        let Some(unit) = order.facts.unit(table, row, None, false) else {
            return;
        };
        let cells: Vec<CellKey> = order
            .room
            .row_cells(unit.table, &unit.row)
            .filter(|cell| cell.unit.field.is_some())
            .cloned()
            .collect();
        for cell in &cells {
            order.room.unoffer(cell);
        }
    }

    /// How many cells and fold units the room's order holds.
    #[must_use]
    pub fn names(&self) -> usize {
        self.room(Room::resident).unwrap_or_default()
    }

    /// The room's id: its audience row's.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// docs/spec/sync/peers.yaml, Carried: the signed header's bytes and signature of the frame
    /// projecting another device's record `principal` of this end's account, which a carried push
    /// sends as its frame (`y`), and the rows it arrives (Departed); none where this end holds
    /// none.
    #[must_use]
    pub fn carried(&self, principal: Principal) -> Option<super::Carried> {
        self.room(|room| {
            let (header, signature) = room.principal(&principal.writer, principal.counter)?;
            let (author, turn) = (header.author, header.turn);
            let arrivals = self
                .moved
                .motions
                .range((author, turn, 0)..=(author, turn, u32::MAX))
                .filter(|(_, (motion, _))| matches!(motion, Motion::Arrive(_)))
                .map(|(_, (_, row))| row.clone())
                .collect();
            Some((header_bytes(header), *signature, arrivals))
        })
        .flatten()
    }

    /// What the cell `(table, row, field)` renders over its landed content, none where this end
    /// holds no write there.
    #[must_use]
    pub fn render(&self, table: &str, row: &str, field: &str) -> Option<storage::room::Rendered> {
        self.peek(|stream, order| {
            let cell = stream.found(order, table, row, field)?;
            Some(order.room.render(&cell))
        })
        .flatten()
    }

    /// The key of the cell `(table, row, field)` in the epoch the row stands in here, none where
    /// this end never keyed it.
    #[must_use]
    pub fn cell(&self, table: &str, row: &str, field: &str) -> Option<CellKey> {
        self.peek(|stream, order| stream.found(order, table, row, field))
            .flatten()
    }

    fn found(&self, order: &Order<'_, '_>, table: &str, row: &str, field: &str) -> Option<CellKey> {
        let Presence::Here(epoch) = self.stands(order, table, row).0 else {
            return None;
        };
        let own = self
            .tables
            .get(table)
            .is_some_and(|merged| merged.contains(field));
        order.facts.cell((table, row, field), own, epoch, false)
    }

    pub(super) fn rank(
        room: &storage::room::Room,
        author: Author,
        turn: u32,
        op: u32,
    ) -> Option<sequence::room::Rank> {
        room.header(author, turn).map(|(header, _)| header.rank(op))
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room, and
    /// the epoch this end's writes of it state, one function of the epoch its latest landing
    /// states and its undecided moves (`lean/Embedded/RoomStore.lean`, `here`). An undecided
    /// arrival its own author withdrew in none, and none an undecided departure of its epoch left,
    /// stands: one is the row's epoch, two hold it out; where none stands, the landed epoch is,
    /// unless an undecided departure of it stands, which withholds the row. The landed epoch is
    /// read from the store in the event that asks.
    pub(super) fn stands(
        &self,
        order: &Order<'_, '_>,
        table: &str,
        row: &str,
    ) -> (Presence, Option<Epoch>) {
        let landed = Read(&order.facts).epoch(table, row);
        let Some(moves) = self.moved.rows.get(&(table.to_owned(), row.to_owned())) else {
            return (Presence::Here(landed), landed);
        };
        let room = &*order.room;
        let undecided = |author: Author, turn: u32, unit: &storage::room::UnitKey| {
            room.live(author, turn) && !room.decided(unit, author, turn, &mut Read(&order.facts))
        };
        let departed = |epoch: Option<Epoch>| {
            moves.leaving(epoch).any(|(author, turn, _, unit)| {
                #[cfg(feature = "counters")]
                STOOD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                undecided(author, turn, unit)
            })
        };
        let withdrawn = |epoch: &Epoch| {
            moves.withdrawn.get(&epoch.digest).is_some_and(|by| {
                by.iter()
                    .any(|(author, turn)| *author == epoch.author && room.live(*author, *turn))
            })
        };
        let standing: Vec<(Option<sequence::room::Rank>, Epoch)> = moves
            .arrivals
            .iter()
            .filter(|((author, turn), (epoch, _, unit))| {
                undecided(*author, *turn, unit) && !withdrawn(epoch) && !departed(Some(*epoch))
            })
            .map(|((author, turn), (epoch, ..))| (Self::rank(room, *author, *turn, 0), *epoch))
            .collect();
        match standing[..] {
            [(_, epoch)] => (Presence::Here(Some(epoch)), Some(epoch)),
            [_, _, ..] => {
                let newest = standing.iter().max_by_key(|(rank, _)| *rank);
                (Presence::HeldOut, newest.map(|(_, epoch)| *epoch))
            }
            [] if departed(landed) => (Presence::Departed, None),
            [] => (Presence::Here(landed), landed),
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: where the row `(table, row)` stands in this room.
    pub fn presence(&mut self, table: &str, row: &str) -> Presence {
        self.lend(|stream, order| stream.stands(order, table, row).0)
            .unwrap_or(Presence::Here(None))
    }

    /// Whether this end met the row `(table, row)` in this room: a write stands at a cell of it,
    /// an undecided move names it, or the store keeps its landing here.
    pub fn holds(&mut self, table: &str, row: &str) -> bool {
        self.lend(|stream, order| stream.holding(order, table, row))
            .unwrap_or_default()
    }

    /// A row of a table the room's frames never write is held by none, and read of none.
    pub(super) fn holding(&self, order: &Order<'_, '_>, table: &str, row: &str) -> bool {
        if !self.tables.contains_key(table) {
            return false;
        }
        self.moved
            .rows
            .contains_key(&(table.to_owned(), row.to_owned()))
            || order
                .facts
                .unit(table, row, None, false)
                .is_some_and(|unit| order.room.row_cells(unit.table, &unit.row).next().is_some())
            || Read(&order.facts).landing(table, row, "").is_some()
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
