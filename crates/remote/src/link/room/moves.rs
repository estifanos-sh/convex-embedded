//! docs/spec/sync/peers.yaml, Departed: the moves a room's undecided frames make of its rows,
//! resident by row and frame, beside the epoch each row's latest landing states, read back from
//! the store for the rows an event names. The decided moves leave nothing of their own: what the
//! marks decided the landing states, and what a signed fact decided never stood, so what a room
//! holds of its moves grows with its undecided frames and never with the rows it ever moved.

use super::cells::Cells;
use super::types::{Epoch, Motion, Named};
use super::{Author, BTreeMap, BTreeSet, Header, Write};

/// A row by its table and the id its frames name it by.
pub(super) type Row = (String, String);

/// docs/spec/sync/peers.yaml, Departed: one row's moves undecided frames this room holds make.
#[derive(Default)]
pub(super) struct Moves {
    /// Each arrival by its frame: the epoch it opened, the departure it names, and the plain fold
    /// unit its marks decide it at.
    pub(super) arrivals: BTreeMap<(Author, u32), (Epoch, [u8; 32], u32)>,
    /// Each departure by its frame: the epoch it left, its op index there, and the plain fold unit
    /// its marks decide it at.
    pub(super) departures: BTreeMap<(Author, u32), (Option<Epoch>, u32, u32)>,
    /// The departures by the epoch each left, so the departures of one epoch are a range.
    left: BTreeSet<(Option<Epoch>, Author, u32)>,
    /// Each arrival digest withdrawn, by the withdrawing frames.
    pub(super) withdrawn: BTreeMap<[u8; 32], BTreeSet<(Author, u32)>>,
}

impl Moves {
    const fn is_empty(&self) -> bool {
        self.arrivals.is_empty() && self.departures.is_empty() && self.withdrawn.is_empty()
    }

    fn depart(&mut self, key: (Author, u32), departure: (Option<Epoch>, u32, u32)) {
        if let Some((left, ..)) = self.departures.insert(key, departure) {
            self.left.remove(&(left, key.0, key.1));
        }
        self.left.insert((departure.0, key.0, key.1));
    }

    fn undepart(&mut self, key: (Author, u32)) {
        if let Some((left, ..)) = self.departures.remove(&key) {
            self.left.remove(&(left, key.0, key.1));
        }
    }

    /// The departures that left `epoch`: each frame, its op index there and its plain fold unit.
    pub(super) fn leaving(
        &self,
        epoch: Option<Epoch>,
    ) -> impl Iterator<Item = (Author, u32, u32, u32)> + '_ {
        let low = (epoch, Author::default(), 0);
        self.left
            .range(low..)
            .take_while(move |(left, ..)| *left == epoch)
            .filter_map(|(_, author, turn)| {
                let (_, op, unit) = self.departures.get(&(*author, *turn))?;
                Some((*author, *turn, *op, *unit))
            })
    }
}

/// docs/spec/sync/peers.yaml, Departed: the undecided moves by row, the motion each held frame's
/// write of a row's own cell made, the rows whose departures moved since [`super::Stream::lost`]
/// last read them, this end's own undecided departures it found lost, and its own undecided
/// arrivals by the departure each names; and the epoch the latest landing of each row an event
/// named states (`landed`, none where it states none or the store kept no landing of it).
#[derive(Default)]
pub(super) struct Moved {
    pub(super) rows: BTreeMap<Row, Moves>,
    pub(super) motions: BTreeMap<(Author, u32, u32), Motion>,
    pub(super) contested: BTreeSet<Row>,
    pub(super) lost: BTreeSet<(Author, u32)>,
    pub(super) own: BTreeMap<[u8; 32], (String, String, Epoch)>,
    pub(super) landed: Landed,
}

/// docs/spec/sync/peers.yaml, Departed: the epoch the latest landing of each row an event named
/// states, by table then row, so a lookup borrows the names it is asked by.
#[derive(Default)]
pub(super) struct Landed(BTreeMap<String, BTreeMap<String, Option<Epoch>>>);

impl Landed {
    /// Whether an event named the row since the last evict, so its epoch is read.
    pub(super) fn read(&self, table: &str, row: &str) -> bool {
        self.0.get(table).is_some_and(|rows| rows.contains_key(row))
    }

    /// The epoch the row's latest landing states, none where it states none or no event read it.
    pub(super) fn epoch(&self, table: &str, row: &str) -> Option<Epoch> {
        self.0.get(table)?.get(row).copied().flatten()
    }

    pub(super) fn insert(&mut self, table: &str, row: &str, epoch: Option<Epoch>) {
        let rows = match self.0.get_mut(table) {
            Some(rows) => rows,
            None => self.0.entry(table.to_owned()).or_default(),
        };
        match rows.get_mut(row) {
            Some(held) => *held = epoch,
            None => {
                rows.insert(row.to_owned(), epoch);
            }
        }
    }

    pub(super) fn len(&self) -> usize {
        self.0.values().map(BTreeMap::len).sum()
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = (&String, &String)> + '_ {
        self.0
            .iter()
            .flat_map(|(table, rows)| rows.keys().map(move |row| (table, row)))
    }
}

impl Moved {
    /// A frame's named writes numbered in `cells`, each in the epoch it states, an arrival's own
    /// writes of its row in the epoch the arrival opens; its motions noted. `me` is this end's
    /// author, whose arrivals a lost departure withdraws.
    pub(super) fn admit(
        &mut self,
        cells: &mut Cells,
        me: Author,
        header: &Header,
        named: &[Named],
    ) -> Vec<Write> {
        let key = (header.author, header.turn);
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
        let mut writes = Vec::with_capacity(named.len());
        for (op, write) in named.iter().enumerate() {
            let epoch = if arrived.contains(&(write.table.as_str(), write.row.as_str())) {
                Some(opened)
            } else {
                write.epoch
            };
            let (unit, cell) = cells.cell(&write.table, &write.row, &write.field, write.own, epoch);
            writes.push(Write {
                unit,
                cell,
                effect: write.effect,
            });
            if write.motion == Motion::Stay {
                continue;
            }
            self.motions.insert((key.0, key.1, cell), write.motion);
            let row = (write.table.clone(), write.row.clone());
            let held = self.rows.entry(row.clone()).or_default();
            match write.motion {
                Motion::Arrive(departure) => {
                    held.arrivals.insert(key, (opened, departure, unit));
                    if header.author == me {
                        self.own.insert(departure, (row.0, row.1, opened));
                    }
                }
                Motion::Depart => {
                    held.depart(
                        key,
                        (write.epoch, u32::try_from(op).unwrap_or(u32::MAX), unit),
                    );
                    self.contested.insert(row);
                }
                Motion::Withdraw(arrival) => {
                    held.withdrawn.entry(arrival).or_default().insert(key);
                }
                Motion::Stay => {}
            }
        }
        writes
    }

    /// The frame `key` let go: its moves leave the undecided ones and leave nothing else
    /// (docs/spec/sync/peers.yaml, Departed).
    pub(super) fn decide(&mut self, cells: &Cells, key: (Author, u32)) {
        let motions: Vec<(u32, Motion)> = self
            .motions
            .range((key.0, key.1, 0)..=(key.0, key.1, u32::MAX))
            .map(|((.., cell), motion)| (*cell, *motion))
            .collect();
        self.lost.remove(&key);
        for (cell, motion) in motions {
            self.motions.remove(&(key.0, key.1, cell));
            let Some((table, row, ..)) = cells.names.get(&cell) else {
                continue;
            };
            let row = (table.clone(), row.clone());
            let Some(moves) = self.rows.get_mut(&row) else {
                continue;
            };
            match motion {
                Motion::Arrive(departure) => {
                    if let Some((epoch, ..)) = moves.arrivals.remove(&key)
                        && self
                            .own
                            .get(&departure)
                            .is_some_and(|(.., own)| *own == epoch)
                    {
                        self.own.remove(&departure);
                    }
                }
                Motion::Depart => {
                    moves.undepart(key);
                }
                Motion::Withdraw(arrival) => {
                    if let Some(by) = moves.withdrawn.get_mut(&arrival) {
                        by.remove(&key);
                        if by.is_empty() {
                            moves.withdrawn.remove(&arrival);
                        }
                    }
                }
                Motion::Stay => {}
            }
            if moves.is_empty() {
                self.rows.remove(&row);
            }
        }
    }

    /// The landed epochs of the rows no undecided move names let go, kept in the store already.
    pub(super) fn evict(&mut self) {
        let rows = &self.rows;
        for (table, held) in &mut self.landed.0 {
            held.retain(|row, _| rows.contains_key(&(table.clone(), row.clone())));
        }
        self.landed.0.retain(|_, held| !held.is_empty());
    }

    /// How many undecided moves, held motions, own arrivals, lost departures and landed epochs it
    /// holds.
    pub(super) fn resident(&self) -> usize {
        self.rows
            .values()
            .map(|moves| moves.arrivals.len() + moves.departures.len() + moves.withdrawn.len())
            .sum::<usize>()
            + self.motions.len()
            + self.own.len()
            + self.lost.len()
            + self.landed.len()
    }
}
