//! docs/spec/sync/peers.yaml, Released, Ranked

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

use sequence::room::{self, Author, Rank};
use value::Value;

use super::order::{Cell, CellKey, Epoch, Room, RowKey, UnitKey, VISITED, WALKED, count, saturate};
use crate::room::{Motion, Order, Presence};

/// docs/spec/sync/peers.yaml, Checked
pub type Tables = BTreeMap<String, BTreeSet<String>>;

/// What a cell renders over its landed content: its standing reset, by its author, turn and op
/// index, and the amounts of the sums that add over it, or over the landed content where none
/// stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub standing: Option<(Author, u32, u32)>,
    pub sum: i64,
}

/// docs/spec/sync/peers.yaml, Released: what a room shows at one cell of a row, which the row's
/// render folds over the row's landed copy. A plain field's cell shows the value of the
/// write standing there, whoever wrote it (`Value`, none for an unset), or none (`Landed`: the
/// landed copy's value). The row's own cell (the field `""`) shows a standing insert (`Value`, the
/// row's image: the row is present where the landed copy holds none), a standing delete
/// (`Deleted`), a departure standing in the row's epoch (`Withheld`: fields/disclosure.yaml,
/// Withheld), or none (`Landed`). A collaborative field's cell shows the field-log rows other
/// accounts' records stand placed with there (`Logged`), each filed as its writer's pending row and
/// folded with the field (Placed), with the rows a verdict took back since its last render; or, for
/// a count, the sum the standing records add over the landed copy's value (`Summed`, 0 where none
/// stands; Ranked). A held field's cell shows the room records other accounts' frames stand
/// placed with there (`Held`), each filed in the field's held engine as a room record (Placed) and
/// ranked by its frame's room rank, with the records a landing's marks decided or a switch held
/// out since its last render (`taken`) and those a verdict, a `Remove`, a conviction or a cut took
/// back (`dropped`).
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Landed,
    Value(Option<value::Value>),
    Deleted,
    Withheld,
    Logged {
        rows: Vec<Vec<u8>>,
        taken: Vec<Vec<u8>>,
    },
    Summed(i64),
    Held {
        principal: [u8; sequence::chunk::rank::PRINCIPAL],
        placed: Vec<Placed>,
        taken: Vec<(sequence::Writer, i64)>,
        dropped: Vec<(sequence::Writer, i64)>,
    },
}

/// docs/spec/sync/peers.yaml, Ranked, Placed: a room record of a held field as its frame carries
/// it: its writer, counter, room rank, rows, its writer's index (Indexed) and seed digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub writer: sequence::Writer,
    pub counter: i64,
    pub rank: Rank,
    pub rows: Vec<u8>,
    pub index: Option<u32>,
    pub seed: Option<u128>,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed, Placed: an own held record as a room frame carries
/// it.
pub type Framed = (sequence::Writer, Option<u32>, Vec<u8>, Option<u128>);

/// docs/spec/sync/peers.yaml, Released: how a write moved at its cell since the last render:
/// placed, or taken out, then with whether its frame still stood (a landing's marks decided it)
/// or not (a verdict, a `Remove` or a cut took it back), and the collaborative value it set
/// (a field-log row's bytes, a held record), which the render that takes it out reads whatever
/// was pruned since.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Placed,
    Left {
        live: bool,
        value: Option<value::Value>,
    },
}

/// `key`'s write moved at `cell` since the last render ([`Room::took`]).
pub(super) fn note(
    changes: &mut BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    cell: &CellKey,
    key: (Author, u32, u32),
    change: Change,
) {
    let changes = match changes.get_mut(cell) {
        Some(changes) => changes,
        None => changes.entry(cell.clone()).or_default(),
    };
    if changes.remove(&key).is_none() {
        changes.insert(key, change);
    }
}

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id the store files
/// it under, and what the room shows at each of its cells.
#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    pub table: String,
    /// The row as the room names it.
    pub row: String,
    pub id: String,
    pub cells: Vec<(String, Shown)>,
}

/// What the store holds of a row a frame names: the id it files the row under, whether the row
/// shows this device's own writes alone over its landed answer, and its value, none where it
/// holds no row (docs/spec/sync/peers.yaml, Released).
#[derive(Clone, Debug, PartialEq)]
pub struct RowState {
    pub id: String,
    pub switched: bool,
    pub image: Option<value::Value>,
}

impl Room {
    /// docs/spec/sync/peers.yaml, Released: the cells a placement, a landing, a verdict, a removal,
    /// a cut or a floor's move touched since the last render, each once, so a render of the
    /// device's rows costs what moved and never the room.
    pub fn changed(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.moved.iter()
    }

    pub fn row_changed<'a>(
        &'a self,
        table: u32,
        row: &'a RowKey,
    ) -> impl Iterator<Item = &'a CellKey> + 'a {
        let low = CellKey {
            unit: UnitKey {
                table,
                row: row.clone(),
                field: None,
            },
            field: 0,
            epoch: None,
        };
        self.moved
            .range(low..)
            .take_while(move |cell| cell.unit.table == table && cell.unit.row == *row)
    }

    #[must_use]
    pub fn owes(&self) -> bool {
        !self.moved.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Released: the writes placed at `cell` (`true`) or taken out of
    /// it (`false`) since the last render, or, where its last render reached no store or took
    /// back what it offered ([`Room::unoffer`]), none: its render then offers every write
    /// standing there.
    pub fn took(&mut self, cell: &CellKey) -> Option<BTreeMap<(Author, u32, u32), Change>> {
        let changes = self.changes.remove(cell).unwrap_or_default();
        if self.unoffered.remove(cell) {
            return None;
        }
        count(VISITED, changes.len());
        Some(changes)
    }

    pub fn unoffer(&mut self, cell: &CellKey) {
        if self.cells.contains_key(cell) {
            self.unoffered.insert(cell.clone());
        }
    }

    pub fn rendered(&mut self) {
        self.changes.clear();
        self.moved.clear();
    }

    /// docs/spec/sync/peers.yaml, Released: this end's own write `key` stands at `cell`, which the
    /// row's document holds already from its commit: the cell renders again only where another
    /// write stands there.
    pub fn own(&mut self, cell: &CellKey, key: (Author, u32, u32)) {
        if self.render(cell).standing == Some(key) {
            self.moved.remove(cell);
        }
    }

    /// docs/spec/sync/peers.yaml, Projected: the writes standing placed and undecided at `cell`,
    /// each by its record and op index, every one whatever its rank: a collaborative field's rows
    /// fold together (fields/conflicts.yaml, Siblings, Exact).
    pub fn writes(&self, cell: &CellKey) -> impl Iterator<Item = (Author, u32, u32)> + '_ {
        self.cells
            .get(cell)
            .map_or_default(Cell::placed)
            .into_iter()
    }

    /// docs/spec/sync/peers.yaml, Ranked: what the sums of the authors `counted` answers add at
    /// `cell`: those ranked above its standing reset, every placed one where none stands.
    #[must_use]
    pub fn summed(&self, cell: &CellKey, counted: &dyn Fn(Author) -> bool) -> i64 {
        let Some(held) = self.cells.get(cell) else {
            return 0;
        };
        let above = held.floor().map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let from = standing.map_or(Unbounded, Excluded);
        let sum = held
            .sums
            .amounts
            .range((from, Unbounded))
            .filter(|(rank, _)| counted(rank.author))
            .fold(0, |sum: i128, (_, amount)| sum + i128::from(*amount));
        saturate(sum)
    }

    /// docs/spec/sync/peers.yaml, Released: the records with a write placed at a cell, in order:
    /// those whose cells this end shows.
    pub fn shown(&self) -> impl Iterator<Item = (Author, u32)> + '_ {
        self.frames
            .iter()
            .filter(|(_, held)| held.placed > 0)
            .map(|(key, _)| *key)
    }

    /// What `cell` renders over its landed content (docs/spec/sync/peers.yaml, Ranked; the record
    /// floor): its standing reset and the sums ranked above it, every placed sum where none
    /// stands, which the cell's total holds with no walk. A record the floor absorbs keeps no reset
    /// in a cell's live set, so the standing reset is the greatest live one above the floor.
    #[must_use]
    pub fn render(&self, cell: &CellKey) -> Rendered {
        let Some(held) = self.cells.get(cell) else {
            return Rendered::default();
        };
        let above = held.floor().map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let mut walked = usize::from(standing.is_some());
        let sum = standing.map_or(held.sums.total, |rank| {
            held.sums.amounts.range((Excluded(rank), Unbounded)).fold(
                0,
                |sum: i128, (_, amount)| {
                    walked += 1;
                    sum + i128::from(*amount)
                },
            )
        });
        let sum = saturate(sum);
        count(WALKED, walked);
        Rendered {
            standing: standing.map(|rank| (rank.author, rank.turn, rank.op)),
            sum,
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the greatest undecided write `by` answers for at
    /// `cell` above its landed floor, by its author, turn and op index: a switched row's render
    /// takes this device's own alone.
    #[must_use]
    pub fn standing(
        &self,
        cell: &CellKey,
        by: &dyn Fn(Author) -> bool,
    ) -> Option<(Author, u32, u32)> {
        let held = self.cells.get(cell)?;
        let above = held.floor().map_or(Unbounded, Excluded);
        let mut walked = 0;
        let found = held
            .live
            .range((above, Unbounded))
            .rev()
            .find(|rank| {
                walked += 1;
                by(rank.author)
            })
            .map(|rank| (rank.author, rank.turn, rank.op));
        count(WALKED, walked);
        found
    }

    /// `cell`'s placed resets from the greatest rank down, each with whether the record floor
    /// absorbs its record: what its standing reset is decided from.
    #[must_use]
    pub fn resets(&self, cell: &CellKey) -> Vec<(Rank, bool)> {
        self.cells
            .get(cell)
            .into_iter()
            .flat_map(|held| held.resets.iter().rev())
            .map(|rank| (*rank, self.absorbed(rank.author, rank.turn)))
            .collect()
    }
}

/// docs/spec/sync/peers.yaml, Released
type Op = (Author, u32, u32);

/// docs/spec/sync/peers.yaml, Released
type Left = (Op, bool, Option<Value>);

/// docs/spec/sync/peers.yaml, Released
#[derive(Clone, Copy, Debug, Default)]
struct Carries {
    held: bool,
    row: bool,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed
type Record<'a> = (
    sequence::Writer,
    i64,
    &'a Vec<u8>,
    Option<u32>,
    Option<u128>,
);

fn record_of(value: Option<&Value>) -> Option<Record<'_>> {
    let Some(Value::Array(record)) = value else {
        return None;
    };
    let [
        Value::Bytes(writer),
        Value::Int64(counter),
        Value::Bytes(rows),
        index,
        seed,
    ] = record.as_slice()
    else {
        return None;
    };
    let index = match index {
        Value::Int64(index) => Some(u32::try_from(*index).ok()?),
        Value::Null => None,
        _ => return None,
    };
    let seed = match seed {
        Value::Bytes(seed) => Some(u128::from_be_bytes(
            <[u8; 16]>::try_from(seed.as_slice()).ok()?,
        )),
        Value::Null => None,
        _ => return None,
    };
    Some((
        sequence::Writer(<[u8; sequence::WRITER]>::try_from(writer.as_slice()).ok()?),
        *counter,
        rows,
        index,
        seed,
    ))
}

fn carrying(me: Author, key: &Op, value: Option<&Value>) -> Carries {
    Carries {
        held: key.0 != me && record_of(value).is_some(),
        row: key.0.account != me.account && matches!(value, Some(Value::Bytes(_))),
    }
}

fn carries(room: &Room, key: &Op) -> Carries {
    carrying(room.me(), key, room.value(key.0, key.1, key.2))
}

/// docs/spec/sync/peers.yaml, Projected
pub fn projected(
    cells: &[(String, Shown)],
    stored: Option<&Value>,
    ours: &dyn Fn(Option<&Value>) -> bool,
) -> bool {
    let inserted = || {
        cells.iter().find_map(|(field, shown)| match shown {
            Shown::Value(Some(image)) if field.is_empty() => Some(image),
            _ => None,
        })
    };
    ours(stored.or_else(inserted))
}

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn rows(&self, again: &BTreeSet<(String, String)>) -> Vec<(String, String)> {
        let mut rows: BTreeSet<(String, String)> = again.clone();
        let units: BTreeSet<&UnitKey> = self.room.changed().map(|cell| &cell.unit).collect();
        for unit in units {
            if let Some((table, row, _)) = self.facts.spell(unit) {
                rows.insert((table, row));
            }
        }
        rows.into_iter().collect()
    }

    /// docs/spec/sync/peers.yaml, Released, Departed; docs/spec/storage/durability.md, Marker
    pub fn renders(
        &mut self,
        (tables, again): (&Tables, &BTreeSet<(String, String)>),
        switched: &dyn Fn(&str, &str, bool) -> bool,
        ours: &dyn Fn(&str, &str, Option<&Value>) -> bool,
        (seen, walked): (&mut dyn FnMut(&Render), &mut u64),
    ) -> Vec<Render> {
        let again: BTreeSet<(String, String)> = again
            .iter()
            .filter(|(table, id)| self.holding(tables, table, id))
            .cloned()
            .collect();
        let rows = self.rows(&again);
        let states = if rows.is_empty() {
            Vec::new()
        } else {
            self.facts.states(&rows).unwrap_or_default()
        };
        let mut renders = Vec::with_capacity(rows.len());
        for ((table, row), state) in rows.into_iter().zip(states) {
            let Some(state) = state else {
                self.unshowing(&table, &row);
                continue;
            };
            let shown = switched(&table, &state.id, state.switched);
            let cells = self.showing((&table, &row), shown, walked);
            if !projected(&cells, state.image.as_ref(), &|value| {
                ours(&table, &state.id, value)
            }) {
                self.unshowing(&table, &row);
                continue;
            }
            let render = Render {
                table,
                row,
                id: state.id,
                cells,
            };
            seen(&render);
            renders.push(render);
        }
        self.room.rendered();
        renders
    }

    /// docs/spec/sync/peers.yaml, Released, Departed
    pub fn showing(
        &mut self,
        (table, row): (&str, &str),
        switched: bool,
        walked: &mut u64,
    ) -> Vec<(String, Shown)> {
        let (presence, epoch) = self.stands(table, row);
        if !matches!(presence, Presence::Here(_)) {
            let shown = if switched {
                Shown::Landed
            } else {
                Shown::Withheld
            };
            return vec![(String::new(), shown)];
        }
        let me = self.room.me();
        let mut shown = Vec::new();
        for (field, cell, own) in self.named_cells(table, row, epoch) {
            if own {
                let at = self.field_shown(&cell, switched, walked);
                shown.push((field, at));
                continue;
            }
            let standing = if switched {
                self.room
                    .standing(&cell, &|author| author.account == me.account)
            } else {
                self.room.render(&cell).standing
            };
            let at = match standing {
                None => Shown::Landed,
                Some((author, turn, op)) => {
                    let moved = self.room.motion(author, turn, op) != Motion::Stay;
                    let value = self.room.value(author, turn, op).cloned();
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

    /// docs/spec/sync/peers.yaml, Released, Ranked; docs/spec/fields/conflicts.yaml, Siblings
    fn field_shown(&mut self, cell: &CellKey, switched: bool, walked: &mut u64) -> Shown {
        let me = self.room.me();
        if switched {
            if let Some(shown) = self.held_switched(cell, walked) {
                return shown;
            }
            return Shown::Summed(
                self.room
                    .summed(cell, &|author| author.account == me.account),
            );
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
        *walked += u64::try_from(placed.len() + left.len()).unwrap_or(u64::MAX);
        let room = &*self.room;
        let moved: Vec<Carries> = placed
            .iter()
            .map(|key| carries(room, key))
            .chain(
                left.iter()
                    .map(|(key, _, value)| carrying(me, key, value.as_ref())),
            )
            .collect();
        let standing = || {
            room.writes(cell)
                .map(|key| carries(room, &key))
                .find(|carries| carries.held || carries.row)
        };
        let found = moved
            .iter()
            .find(|carries| carries.held || carries.row)
            .copied()
            .or_else(standing)
            .unwrap_or_default();
        if found.held {
            return self.held_shown(&placed, &left);
        }
        let row = |key: &Op| match room.value(key.0, key.1, key.2) {
            Some(Value::Bytes(row)) => Some(row.clone()),
            _ => None,
        };
        if found.row {
            Shown::Logged {
                rows: placed
                    .iter()
                    .filter(|(author, ..)| author.account != me.account)
                    .filter_map(row)
                    .collect(),
                taken: left
                    .iter()
                    .filter(|((author, ..), live, _)| author.account != me.account && !*live)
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

    /// docs/spec/sync/peers.yaml, Ranked, Released
    fn held_shown(&self, placed: &[Op], left: &[Left]) -> Shown {
        let room = &*self.room;
        let me = room.me();
        let placed_records = placed
            .iter()
            .filter(|(author, ..)| *author != me)
            .filter_map(|key| {
                let (writer, counter, rows, index, seed) =
                    record_of(room.value(key.0, key.1, key.2))?;
                Some(Placed {
                    writer,
                    counter,
                    rank: super::presence::ranked(room, key.0, key.1, 0)?,
                    rows: rows.clone(),
                    index,
                    seed,
                })
            })
            .collect();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (_, live, value) in left.iter().filter(|((author, ..), ..)| *author != me) {
            if let Some((writer, counter, ..)) = record_of(value.as_ref()) {
                if *live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(self.facts.name()),
            placed: placed_records,
            taken,
            dropped,
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    fn held_switched(&mut self, cell: &CellKey, walked: &mut u64) -> Option<Shown> {
        let me = self.room.me();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (key, change) in self.room.took(cell).into_iter().flatten() {
            if let (Change::Left { live, value }, true) = (change, key.0 != me)
                && let Some((writer, counter, ..)) = record_of(value.as_ref())
            {
                if live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        for key in self
            .room
            .writes(cell)
            .filter(|(author, ..)| author.account != me.account)
        {
            if let Some((writer, counter, ..)) = record_of(self.room.value(key.0, key.1, key.2)) {
                taken.push((writer, counter));
            }
        }
        if taken.is_empty() && dropped.is_empty() {
            return None;
        }
        *walked += u64::try_from(taken.len() + dropped.len()).unwrap_or(u64::MAX);
        self.room.unoffer(cell);
        Some(Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(self.facts.name()),
            placed: Vec::new(),
            taken,
            dropped,
        })
    }

    fn named_cells(
        &self,
        table: &str,
        row: &str,
        epoch: Option<Epoch>,
    ) -> Vec<(String, CellKey, bool)> {
        let Some(unit) = self.facts.unit(table, row, None, false) else {
            return Vec::new();
        };
        let cells: BTreeSet<&CellKey> = self
            .room
            .row_cells(unit.table, &unit.row)
            .chain(self.room.row_changed(unit.table, &unit.row))
            .filter(|cell| cell.epoch() == epoch)
            .collect();
        cells
            .into_iter()
            .filter_map(|cell| {
                let field = self.facts.field(cell)?;
                Some((field, cell.clone(), cell.unit.field.is_some()))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn unshowing(&mut self, table: &str, row: &str) {
        let Some(unit) = self.facts.unit(table, row, None, false) else {
            return;
        };
        let cells: Vec<CellKey> = self
            .room
            .row_cells(unit.table, &unit.row)
            .filter(|cell| cell.unit.field.is_some())
            .cloned()
            .collect();
        for cell in &cells {
            self.room.unoffer(cell);
        }
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn found(
        &self,
        tables: &Tables,
        (table, row, field): (&str, &str, &str),
    ) -> Option<CellKey> {
        let Presence::Here(epoch) = self.stands(table, row).0 else {
            return None;
        };
        let own = tables
            .get(table)
            .is_some_and(|merged| merged.contains(field));
        self.facts.cell((table, row, field), own, epoch, false)
    }

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn holding(&self, tables: &Tables, table: &str, row: &str) -> bool {
        if !tables.contains_key(table) {
            return false;
        }
        self.facts
            .unit(table, row, None, false)
            .is_some_and(|unit| self.room.row_cells(unit.table, &unit.row).next().is_some())
            || self.facts.landed(table, row, "").is_some()
    }
}
