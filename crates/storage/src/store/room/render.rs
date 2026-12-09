//! docs/spec/sync/peers.yaml, Released, Ranked

use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};

use sequence::room::{self, Author, Rank};

use super::order::{Cell, CellKey, Room, RowKey, UnitKey, VISITED, WALKED, count, saturate};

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

/// docs/spec/sync/peers.yaml, Ranked: a room record of a held field as its frame carries it: its
/// writer and counter, its frame's room rank, its rows as its frame spells them, and the index the
/// field's dictionary gave its writer where its author's view held one (Indexed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub writer: sequence::Writer,
    pub counter: i64,
    pub rank: Rank,
    pub rows: Vec<u8>,
    pub index: Option<u32>,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed: an own held record as a room frame carries it: the
/// writer it pushes under, that writer's dictionary index where the field holds one, and its rows
/// spelled for rooms.
pub type Framed = (sequence::Writer, Option<u32>, Vec<u8>);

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
    // A write is placed and taken out in turn, so an entry held is always the other motion.
    if changes.remove(&key).is_none() {
        changes.insert(key, change);
    }
}

/// docs/spec/sync/peers.yaml, Released: one row's render, by its table and the id the store files
/// it under, and what the room shows at each of its cells.
#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    pub table: String,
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

    /// The cells of the row `row` of the table `table` whose render moved since the last render.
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

    /// Whether a cell's render moved since the last render, so a render is owed.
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

    /// `cell`'s next render offers every write standing there.
    pub fn unoffer(&mut self, cell: &CellKey) {
        if self.cells.contains_key(cell) {
            self.unoffered.insert(cell.clone());
        }
    }

    /// The renders of every cell that moved are made: what moves since is the next render's.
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
        let above = held.floor.map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let from = standing.map_or(Unbounded, Excluded);
        let sum = held
            .sums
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
        let above = held.floor.map_or(Unbounded, Excluded);
        let standing = room::stand(
            &mut held.live.range((above, Unbounded)).rev().copied(),
            &mut |_| false,
        );
        let mut walked = usize::from(standing.is_some());
        let sum = standing.map_or(held.total, |rank| {
            held.sums
                .range((Excluded(rank), Unbounded))
                .fold(0, |sum: i128, (_, amount)| {
                    walked += 1;
                    sum + i128::from(*amount)
                })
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
        let above = held.floor.map_or(Unbounded, Excluded);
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
