//! docs/spec/sync/peers.yaml, Departed

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::Author;

use crate::room::{Epoch, Frame, UnitKey};

/// docs/spec/sync/peers.yaml, Departed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Stay,
    Depart,
    Arrive([u8; 32]),
    Withdraw([u8; 32]),
}

#[derive(Default)]
pub struct Moves {
    arrivals: BTreeMap<(Author, u32), (Epoch, [u8; 32])>,
    departures: BTreeMap<(Author, u32), (Option<Epoch>, u32)>,
    left: BTreeSet<(Option<Epoch>, Author, u32)>,
    withdrawn: BTreeMap<[u8; 32], BTreeSet<(Author, u32)>>,
}

impl Moves {
    const fn is_empty(&self) -> bool {
        self.arrivals.is_empty() && self.departures.is_empty() && self.withdrawn.is_empty()
    }

    pub fn arrivals(&self) -> impl Iterator<Item = ((Author, u32), Epoch)> + '_ {
        self.arrivals.iter().map(|(key, (epoch, _))| (*key, *epoch))
    }

    pub fn departures(&self) -> impl Iterator<Item = ((Author, u32), Option<Epoch>, u32)> + '_ {
        self.departures
            .iter()
            .map(|(key, (epoch, op))| (*key, *epoch, *op))
    }

    pub fn leaving(&self, epoch: Option<Epoch>) -> impl Iterator<Item = (Author, u32, u32)> + '_ {
        let low = (epoch, Author::default(), 0);
        self.left
            .range(low..)
            .take_while(move |(left, ..)| *left == epoch)
            .filter_map(|(_, author, turn)| {
                let (_, op) = self.departures.get(&(*author, *turn))?;
                Some((*author, *turn, *op))
            })
    }

    pub fn withdrawn(&self, digest: &[u8; 32]) -> impl Iterator<Item = &(Author, u32)> + '_ {
        self.withdrawn.get(digest).into_iter().flatten()
    }
}

#[derive(Default)]
pub struct Moved {
    rows: BTreeMap<UnitKey, Moves>,
    motions: BTreeMap<(Author, u32, u32), (Motion, UnitKey)>,
    contested: BTreeSet<UnitKey>,
    lost: BTreeSet<(Author, u32)>,
    own: BTreeMap<[u8; 32], (UnitKey, Epoch)>,
}

impl Moved {
    pub(crate) fn note(&mut self, key: (Author, u32), digest: [u8; 32], own: bool, frame: &Frame) {
        let opened = Epoch {
            author: key.0,
            turn: key.1,
            digest,
        };
        for &(op, motion) in &frame.motions {
            let Some(write) = usize::try_from(op)
                .ok()
                .and_then(|at| frame.writes.get(at))
                .filter(|_| motion != Motion::Stay)
            else {
                continue;
            };
            let row = write.cell.unit.clone();
            self.motions
                .insert((key.0, key.1, op), (motion, row.clone()));
            let held = self.rows.entry(row.clone()).or_default();
            match motion {
                Motion::Arrive(departure) => {
                    held.arrivals.insert(key, (opened, departure));
                    if own {
                        self.own.insert(departure, (row, opened));
                    }
                }
                Motion::Depart => {
                    let epoch = write.cell.epoch();
                    if let Some((left, _)) = held.departures.insert(key, (epoch, op)) {
                        held.left.remove(&(left, key.0, key.1));
                    }
                    held.left.insert((epoch, key.0, key.1));
                    self.contested.insert(row);
                }
                Motion::Withdraw(arrival) => {
                    held.withdrawn.entry(arrival).or_default().insert(key);
                }
                Motion::Stay => {}
            }
        }
    }

    pub(crate) fn decide(&mut self, key: (Author, u32)) {
        let motions: Vec<(u32, Motion, UnitKey)> = self
            .motions
            .range((key.0, key.1, 0)..=(key.0, key.1, u32::MAX))
            .map(|((.., op), (motion, row))| (*op, *motion, row.clone()))
            .collect();
        self.lost.remove(&key);
        for (op, motion, row) in motions {
            self.motions.remove(&(key.0, key.1, op));
            let Some(moves) = self.rows.get_mut(&row) else {
                continue;
            };
            match motion {
                Motion::Arrive(departure) => {
                    if let Some((epoch, _)) = moves.arrivals.remove(&key)
                        && self
                            .own
                            .get(&departure)
                            .is_some_and(|(_, own)| *own == epoch)
                    {
                        self.own.remove(&departure);
                    }
                }
                Motion::Depart => {
                    if let Some((left, _)) = moves.departures.remove(&key) {
                        moves.left.remove(&(left, key.0, key.1));
                    }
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

    #[must_use]
    pub fn motion(&self, key: (Author, u32, u32)) -> Motion {
        self.motions
            .get(&key)
            .map_or(Motion::Stay, |(motion, _)| *motion)
    }

    #[must_use]
    pub fn motions(&self, key: (Author, u32)) -> Vec<(u32, Motion)> {
        self.motions
            .range((key.0, key.1, 0)..=(key.0, key.1, u32::MAX))
            .map(|((.., op), (motion, _))| (*op, *motion))
            .collect()
    }

    #[must_use]
    pub fn row(&self, row: &UnitKey) -> Option<&Moves> {
        self.rows.get(row)
    }

    pub fn rows(&self) -> impl Iterator<Item = &UnitKey> + '_ {
        self.rows.keys()
    }

    #[must_use]
    pub fn own(&self, departure: &[u8; 32]) -> Option<&(UnitKey, Epoch)> {
        self.own.get(departure)
    }

    pub fn contested(&mut self) -> BTreeSet<UnitKey> {
        std::mem::take(&mut self.contested)
    }

    pub fn lose(&mut self, key: (Author, u32)) -> bool {
        self.lost.insert(key)
    }

    #[must_use]
    pub fn resident(&self) -> usize {
        self.rows
            .values()
            .map(|moves| moves.arrivals.len() + moves.departures.len() + moves.withdrawn.len())
            .sum::<usize>()
            + self.motions.len()
            + self.own.len()
            + self.lost.len()
    }
}
