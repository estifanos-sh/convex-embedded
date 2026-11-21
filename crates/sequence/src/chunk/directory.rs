//! A chunked container's directory: its chunks in the order of the least name each may hold, the
//! first holding every name below the second's first, and each chunk's place in that order by its
//! number. The id index of a list (`items.rs`) and a keyed container (`keyed.rs`) are one of these
//! over their own names. `packages/embedded/src/sequence/chunk/directory.ts` is the same.

use std::cmp::Ordering;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::key::Inc;

/// How a directory orders, writes and reads the first name of a chunk: a lookup names it as
/// `Name`.
pub trait Edge: Sized {
    type Name: ?Sized;

    fn order(&self, name: &Self::Name) -> Ordering;

    fn write(&self, out: &mut Bytes) -> Result<(), Error>;

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal>;
}

/// One chunk as the directory names it: its number, the least name it may hold, the fold that
/// last wrote it and its entries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf<F> {
    pub number: Inc,
    pub first: F,
    pub version: u32,
    pub entries: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Directory<F> {
    shelves: Vec<Shelf<F>>,
    ranks: FxHashMap<Inc, usize>,
}

impl<F> Default for Directory<F> {
    fn default() -> Self {
        Self {
            shelves: Vec::new(),
            ranks: FxHashMap::default(),
        }
    }
}

impl<F: Edge> Directory<F> {
    #[must_use]
    pub fn new(shelves: Vec<Shelf<F>>) -> Self {
        let ranks = shelves
            .iter()
            .enumerate()
            .map(|(rank, shelf)| (shelf.number, rank))
            .collect();
        Self { shelves, ranks }
    }

    #[must_use]
    pub fn shelves(&self) -> &[Shelf<F>] {
        &self.shelves
    }

    /// The chunk that holds `name` if any does.
    pub fn find(&self, name: &F::Name) -> Result<Inc, Error> {
        let at = self
            .shelves
            .partition_point(|shelf| shelf.first.order(name) != Ordering::Greater);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
            .ok_or_else(unshelved)
    }

    pub fn shelf(&mut self, number: Inc) -> Result<&mut Shelf<F>, Error> {
        let rank = self.ranks.get(&number).copied().ok_or_else(unshelved)?;
        self.shelves.get_mut(rank).ok_or_else(unshelved)
    }

    /// The chunk after `number`, if one does.
    #[must_use]
    pub fn next(&self, number: Inc) -> Option<&Shelf<F>> {
        let rank = self.ranks.get(&number)?;
        self.shelves.get(rank + 1)
    }

    /// Every split a fold's finish made, in one pass: each chunk split off after the one it was
    /// cut from, a later split of that one before it. Seating once a finish costs the shelves
    /// once, as writing the directory does, however many chunks it split.
    pub fn seat(&mut self, mut seats: Seats<F>) -> Result<(), Error> {
        let Some(first) = self
            .shelves
            .iter()
            .position(|shelf| seats.after.contains_key(&shelf.number))
        else {
            return if seats.after.is_empty() {
                Ok(())
            } else {
                Err(unshelved())
            };
        };
        let mut shelves = Vec::with_capacity(self.shelves.len() + seats.made.len());
        let mut stack = Vec::new();
        for shelf in self.shelves.drain(..) {
            stack.push(shelf);
            while let Some(shelf) = stack.pop() {
                for number in seats.after.remove(&shelf.number).unwrap_or_default() {
                    stack.push(seats.made.remove(&number).ok_or_else(unshelved)?);
                }
                shelves.push(shelf);
            }
        }
        self.shelves = shelves;
        if !seats.after.is_empty() || !seats.made.is_empty() {
            return Err(unshelved());
        }
        for (rank, shelf) in self.shelves.iter().enumerate().skip(first) {
            self.ranks.insert(shelf.number, rank);
        }
        Ok(())
    }

    pub fn write(&self, out: &mut Bytes) -> Result<(), Error> {
        out.count(self.shelves.len());
        for shelf in &self.shelves {
            out.u32(shelf.number);
            shelf.first.write(out)?;
            out.u32(shelf.version);
            out.u32(shelf.entries);
        }
        Ok(())
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let n = reader.count()?;
        let mut shelves = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            shelves.push(Shelf {
                number: reader.u32()?,
                first: F::read(reader)?,
                version: reader.u32()?,
                entries: reader.u32()?,
            });
        }
        Ok(Self::new(shelves))
    }
}

/// The chunks a fold's finish split off a directory's, seated in it once at the finish's end.
pub struct Seats<F> {
    made: FxHashMap<Inc, Shelf<F>>,
    after: FxHashMap<Inc, Vec<Inc>>,
}

impl<F> Default for Seats<F> {
    fn default() -> Self {
        Self {
            made: FxHashMap::default(),
            after: FxHashMap::default(),
        }
    }
}

impl<F: Edge> Seats<F> {
    /// A chunk split after `number`, the new one holding names from `made`'s first.
    pub fn split(&mut self, number: Inc, made: Shelf<F>) {
        self.after.entry(number).or_default().push(made.number);
        self.made.insert(made.number, made);
    }

    /// The chunk `number` names, one split off in this finish or one `directory` holds.
    pub fn shelf<'a>(
        &'a mut self,
        directory: &'a mut Directory<F>,
        number: Inc,
    ) -> Result<&'a mut Shelf<F>, Error> {
        match self.made.get_mut(&number) {
            Some(made) => Ok(made),
            None => directory.shelf(number),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unshelved() -> Error {
    Error::mismatch("a directory holds no chunk")
}
