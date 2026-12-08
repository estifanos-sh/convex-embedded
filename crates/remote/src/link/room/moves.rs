//! docs/spec/sync/peers.yaml, Departed: the moves a room's frames make of its rows, the undecided
//! ones resident by row and frame, and what the decided ones leave, one record a row in the store
//! read back for the rows an event names, so what a room holds of its moves grows with its
//! undecided frames and never with the rows it ever moved.

use sequence::room::Rank;

use super::cells::Cells;
use super::types::{Epoch, Motion, Named};
use super::wired::{author_decode, author_encode};
use super::{Author, BTreeMap, BTreeSet, Header, Reader, Refusal, Write, Writer};

/// A row by its table and the id its frames name it by.
pub(super) type Row = (String, String);

/// docs/spec/sync/peers.yaml, Departed: one row's moves undecided frames this room holds make.
#[derive(Default)]
pub(super) struct Moves {
    /// Each arrival by its frame: the epoch it opened, the departure it names, and the plain fold
    /// unit its marks decide it at.
    pub(super) arrivals: BTreeMap<(Author, u32), (Epoch, [u8; 32], u32)>,
    /// Each departure by its frame: the epoch it left and its op index there.
    pub(super) departures: BTreeMap<(Author, u32), (Option<Epoch>, u32)>,
    /// Each arrival digest withdrawn, by the authors that withdrew it.
    pub(super) withdrawn: BTreeMap<[u8; 32], BTreeSet<Author>>,
}

impl Moves {
    const fn is_empty(&self) -> bool {
        self.arrivals.is_empty() && self.departures.is_empty() && self.withdrawn.is_empty()
    }
}

/// docs/spec/sync/peers.yaml, Departed: what the decided moves of one row leave, each as it stood
/// when its frame was decided: the arrivals no departure closed or its author withdrew, by epoch
/// and rank; whether an arrival stood that a departure closed and a later arrival let go
/// (`arrived`); the departures, by the epoch they left and their rank, the greatest an epoch, and
/// whether they closed an arrival (`true`); and the withdrawals, by the arrival's digest and its
/// author, which outlive the arrival and the departures of its epoch, so one withdrawn arrival and
/// a departure of its epoch leave one record in whatever order they are decided. A move a later
/// arrival closes leaves nothing past it, so the record holds the row's current epoch and the
/// moves undecided beside it, never its history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Decided {
    pub(super) arrived: bool,
    pub(super) open: Vec<(Epoch, Rank)>,
    pub(super) left: Vec<(Option<Epoch>, Rank, bool)>,
    pub(super) withdrawn: Vec<([u8; 32], Author)>,
}

impl Decided {
    pub(super) fn is_empty(&self) -> bool {
        !self.arrived && self.open.is_empty() && self.left.is_empty() && self.withdrawn.is_empty()
    }

    /// Whether an arrival of the row stood that a departure closed.
    pub(super) fn arrived(&self) -> bool {
        self.arrived || self.left.iter().any(|(.., closed)| *closed)
    }

    fn arrive(&mut self, epoch: Epoch, rank: Rank) {
        if let Some(closed) = self.left.iter_mut().find(|(left, ..)| *left == Some(epoch)) {
            closed.2 = true;
            return;
        }
        // docs/spec/sync/peers.yaml, Departed: the arrival opens the row's current epoch, so a
        // closed arrival before it leaves only that one stood, and a departure of the row's
        // first presence ranked below it leaves nothing. A departure of an epoch whose arrival is
        // not decided yet stays until that arrival closes it, whatever the order.
        if self.left.iter().any(|(.., closed)| *closed) {
            self.arrived = true;
        }
        self.left
            .retain(|(epoch, left, closed)| !closed && (epoch.is_some() || *left > rank));
        if !self.withdrew(&epoch.digest, epoch.author) {
            self.open.push((epoch, rank));
        }
    }

    fn depart(&mut self, epoch: Option<Epoch>, rank: Rank) {
        if epoch.is_some_and(|epoch| self.withdrew(&epoch.digest, epoch.author)) {
            return;
        }
        let closed = match self.open.iter().position(|(open, _)| Some(*open) == epoch) {
            Some(at) => {
                self.open.swap_remove(at);
                true
            }
            None => false,
        };
        match self.left.iter_mut().find(|(left, ..)| *left == epoch) {
            Some(held) => {
                held.1 = held.1.max(rank);
                held.2 |= closed;
            }
            None => self.left.push((epoch, rank, closed)),
        }
    }

    fn withdraw(&mut self, digest: [u8; 32], author: Author) {
        let named = |epoch: &Epoch| epoch.digest == digest && epoch.author == author;
        self.open.retain(|(epoch, _)| !named(epoch));
        self.left
            .retain(|(epoch, ..)| !epoch.as_ref().is_some_and(named));
        if !self.withdrawn.contains(&(digest, author)) {
            self.withdrawn.push((digest, author));
        }
    }

    /// Whether `author` withdrew the arrival `digest`.
    pub(super) fn withdrew(&self, digest: &[u8; 32], author: Author) -> bool {
        self.withdrawn.contains(&(*digest, author))
    }

    /// Whether a decided departure left `epoch`.
    pub(super) fn departed(&self, epoch: Option<Epoch>) -> bool {
        self.left.iter().any(|(left, ..)| *left == epoch)
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.bool(self.arrived);
        out.list(&self.open, &mut |out, (epoch, rank)| {
            epoch.encode(out);
            rank_encode(out, rank);
        });
        out.list(&self.left, &mut |out, (epoch, rank, closed)| {
            out.option(epoch.as_ref(), &mut |out, epoch| epoch.encode(out));
            rank_encode(out, rank);
            out.bool(*closed);
        });
        out.list(&self.withdrawn, &mut |out, (digest, author)| {
            out.raw(digest);
            author_encode(out, *author);
        });
        out.finish()
    }

    pub(super) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let arrived = input.bool()?;
        let open = input.list(&mut |input| Ok((Epoch::decode(input)?, rank_decode(input)?)))?;
        let left = input.list(&mut |input| {
            Ok((
                input.option(&mut Epoch::decode)?,
                rank_decode(input)?,
                input.bool()?,
            ))
        })?;
        let withdrawn = input.list(&mut |input| Ok((input.array()?, author_decode(input)?)))?;
        input.finish()?;
        Ok(Self {
            arrived,
            open,
            left,
            withdrawn,
        })
    }
}

fn rank_encode(out: &mut Writer, rank: &Rank) {
    out.u32(rank.era.successions);
    out.u32(rank.era.removals);
    out.u64(rank.depth);
    author_encode(out, rank.author);
    out.u32(rank.turn);
    out.u32(rank.op);
}

fn rank_decode(input: &mut Reader<'_>) -> Result<Rank, Refusal> {
    Ok(Rank {
        era: sequence::room::Era {
            successions: input.u32()?,
            removals: input.u32()?,
        },
        depth: input.u64()?,
        author: author_decode(input)?,
        turn: input.u32()?,
        op: input.u32()?,
    })
}

/// One move a decided frame made of a row.
enum Fact {
    Arrive(Epoch),
    Depart(Option<Epoch>, u32),
    Withdraw([u8; 32]),
}

/// docs/spec/sync/peers.yaml, Departed: the undecided moves by row, the motion each held frame's
/// write of a row's own cell made, the rows whose departures moved since [`super::Stream::lost`]
/// last read them, this end's own undecided departures it found lost, and its own undecided
/// arrivals by the departure each names; and what the decided moves of the rows an event named
/// left (`decided`, none where the store keeps nothing of a row), the rows a frame moved whose
/// record is not read yet, and whether the store may keep any record (unknown until first asked).
#[derive(Default)]
pub(super) struct Moved {
    pub(super) rows: BTreeMap<Row, Moves>,
    pub(super) motions: BTreeMap<(Author, u32, u32), Motion>,
    pub(super) contested: BTreeSet<Row>,
    pub(super) lost: BTreeSet<(Author, u32)>,
    pub(super) own: BTreeMap<[u8; 32], (String, String, Epoch)>,
    pub(super) decided: BTreeMap<Row, Option<Decided>>,
    pub(super) unrecalled: BTreeSet<Row>,
    pub(super) stored: Option<bool>,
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
            if !self.decided.contains_key(&row) {
                self.unrecalled.insert(row.clone());
            }
            let held = self.rows.entry(row.clone()).or_default();
            match write.motion {
                Motion::Arrive(departure) => {
                    held.arrivals.insert(key, (opened, departure, unit));
                    if header.author == me {
                        self.own.insert(departure, (row.0, row.1, opened));
                    }
                }
                Motion::Depart => {
                    held.departures
                        .insert(key, (write.epoch, u32::try_from(op).unwrap_or(u32::MAX)));
                    self.contested.insert(row);
                }
                Motion::Withdraw(arrival) => {
                    held.withdrawn
                        .entry(arrival)
                        .or_default()
                        .insert(header.author);
                }
                Motion::Stay => {}
            }
        }
        writes
    }

    /// The rows the moves of the frame `key` name, where it made any.
    pub(super) fn named(&self, cells: &Cells, key: (Author, u32)) -> Vec<Row> {
        self.motions
            .range((key.0, key.1, 0)..=(key.0, key.1, u32::MAX))
            .filter_map(|((.., cell), _)| cells.names.get(cell))
            .map(|(table, row, ..)| (table.clone(), row.clone()))
            .collect()
    }

    /// The frame `key` let go: its moves leave the undecided ones, and, where it stood decided at
    /// `rank` (its rank at op 0), go into its rows' decided records, which the caller read first.
    /// Answers the rows whose record moved.
    pub(super) fn decide(
        &mut self,
        cells: &Cells,
        key: (Author, u32),
        rank: Option<Rank>,
    ) -> Vec<Row> {
        let motions: Vec<(u32, Motion)> = self
            .motions
            .range((key.0, key.1, 0)..=(key.0, key.1, u32::MAX))
            .map(|((.., cell), motion)| (*cell, *motion))
            .collect();
        self.lost.remove(&key);
        let mut changed = Vec::new();
        for (cell, motion) in motions {
            self.motions.remove(&(key.0, key.1, cell));
            let Some((table, row, ..)) = cells.names.get(&cell) else {
                continue;
            };
            let row = (table.clone(), row.clone());
            let Some(moves) = self.rows.get_mut(&row) else {
                continue;
            };
            let fact = match motion {
                Motion::Arrive(_) => moves.arrivals.remove(&key).map(|(epoch, departure, _)| {
                    if self
                        .own
                        .get(&departure)
                        .is_some_and(|(.., own)| *own == epoch)
                    {
                        self.own.remove(&departure);
                    }
                    Fact::Arrive(epoch)
                }),
                Motion::Depart => moves
                    .departures
                    .remove(&key)
                    .map(|(epoch, op)| Fact::Depart(epoch, op)),
                Motion::Withdraw(arrival) => {
                    if let Some(by) = moves.withdrawn.get_mut(&arrival) {
                        by.remove(&key.0);
                        if by.is_empty() {
                            moves.withdrawn.remove(&arrival);
                        }
                    }
                    Some(Fact::Withdraw(arrival))
                }
                Motion::Stay => None,
            };
            if moves.is_empty() {
                self.rows.remove(&row);
            }
            let fact = match (fact, rank) {
                (Some(Fact::Withdraw(arrival)), _) => Fact::Withdraw(arrival),
                (Some(fact), Some(_)) => fact,
                _ => continue,
            };
            let record = self
                .decided
                .entry(row.clone())
                .or_insert(None)
                .get_or_insert_with(Decided::default);
            match (fact, rank) {
                (Fact::Withdraw(arrival), _) => record.withdraw(arrival, key.0),
                (Fact::Arrive(epoch), Some(rank)) => record.arrive(epoch, rank),
                (Fact::Depart(epoch, op), Some(rank)) => record.depart(epoch, Rank { op, ..rank }),
                (Fact::Arrive(_) | Fact::Depart(..), None) => continue,
            }
            changed.push(row);
        }
        changed
    }

    /// What the decided moves of the rows no undecided move names left let go, kept in the store
    /// already.
    pub(super) fn evict(&mut self) {
        let rows = &self.rows;
        self.decided.retain(|row, _| rows.contains_key(row));
    }

    /// How many undecided moves, held motions, own arrivals and lost departures it holds, and
    /// rows whose decided record it holds.
    pub(super) fn resident(&self) -> usize {
        self.rows
            .values()
            .map(|moves| moves.arrivals.len() + moves.departures.len() + moves.withdrawn.len())
            .sum::<usize>()
            + self.motions.len()
            + self.own.len()
            + self.lost.len()
            + self.decided.len()
            + self.unrecalled.len()
    }
}

/// docs/spec/sync/peers.yaml, Departed: the record an arrival, a departure of its epoch and its
/// author's withdrawal of it leave, decided in each of their six orders, by the order's name, with
/// whether the row's arrival stood; one record and `false` in every order.
#[cfg(feature = "counters")]
#[must_use]
pub fn orders() -> Vec<(String, Vec<u8>, bool)> {
    let (mover, other) = (
        Author {
            account: 1,
            device: 1,
        },
        Author {
            account: 2,
            device: 1,
        },
    );
    let epoch = Epoch {
        author: mover,
        turn: 3,
        digest: [9; 32],
    };
    let rank = |author: Author, turn: u32| Rank {
        era: sequence::room::Era::default(),
        depth: u64::from(turn),
        author,
        turn,
        op: 0,
    };
    let mut orders = Vec::new();
    for order in ["ADW", "DAW", "AWD", "WAD", "WDA", "DWA"] {
        let mut decided = Decided::default();
        for step in order.chars() {
            match step {
                'A' => decided.arrive(epoch, rank(mover, 3)),
                'D' => decided.depart(Some(epoch), rank(other, 7)),
                _ => decided.withdraw(epoch.digest, mover),
            }
        }
        orders.push((order.to_owned(), decided.encode(), decided.arrived()));
    }
    orders
}

/// docs/spec/sync/peers.yaml, Departed: two epochs of one row, each an arrival and its departure
/// (ranks 3, 4 and 5, 6), decided in each of their 24 orders, by the order's name, with the
/// epochs left open and whether the row's arrival stood; the same in every order.
#[cfg(feature = "counters")]
#[must_use]
pub fn epochs() -> Vec<(String, Vec<u32>, bool)> {
    let mover = Author {
        account: 1,
        device: 1,
    };
    let epoch = |turn: u32| Epoch {
        author: mover,
        turn,
        digest: [u8::try_from(turn).unwrap_or(0); 32],
    };
    let rank = |turn: u32| Rank {
        era: sequence::room::Era::default(),
        depth: u64::from(turn),
        author: mover,
        turn,
        op: 0,
    };
    let mut orders = Vec::new();
    let mut steps = vec!['a', 'd', 'A', 'D'];
    permute(&mut steps, 0, &mut |order| {
        let mut decided = Decided::default();
        for step in order {
            match step {
                'a' => decided.arrive(epoch(3), rank(3)),
                'd' => decided.depart(Some(epoch(3)), rank(4)),
                'A' => decided.arrive(epoch(5), rank(5)),
                _ => decided.depart(Some(epoch(5)), rank(6)),
            }
        }
        let open = decided.open.iter().map(|(epoch, _)| epoch.turn).collect();
        orders.push((order.iter().collect(), open, decided.arrived()));
    });
    orders
}

#[cfg(feature = "counters")]
fn permute(steps: &mut [char], at: usize, each: &mut dyn FnMut(&[char])) {
    if at == steps.len() {
        each(steps);
        return;
    }
    for next in at..steps.len() {
        steps.swap(at, next);
        permute(steps, at + 1, each);
        steps.swap(at, next);
    }
}
