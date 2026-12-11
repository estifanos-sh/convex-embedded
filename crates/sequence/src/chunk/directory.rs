use std::cmp::Ordering;

use super::Chosen;
use value::{Reader, Refusal, Writer as Bytes};

use crate::error::Error;

use super::key::Inc;
use super::pages::{Pages, Weighed};
use super::router::Ranks;

pub trait Edge: Sized {
    type Name: ?Sized;

    fn order(&self, name: &Self::Name) -> Ordering;

    fn write(&self, out: &mut Bytes) -> Result<(), Error>;

    fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Shelf<F> {
    pub number: Inc,
    pub first: F,
    pub version: u32,
    pub entries: u32,
}

impl<F: Edge> Weighed for Shelf<F> {
    const CHAINED: bool = false;

    fn bytes(&self, _: Option<&Self>) -> usize {
        let mut out = Bytes::measure();
        out.u32(self.number);
        if self.first.write(&mut out).is_err() {
            return 0;
        }
        out.u32(self.version);
        out.u32(self.entries);
        out.size()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Directory<F> {
    shelves: Pages<Shelf<F>>,
    ranks: Ranks,
}

impl<F> Default for Directory<F> {
    fn default() -> Self {
        Self {
            shelves: Pages::default(),
            ranks: Ranks::default(),
        }
    }
}

impl<F: Edge + Clone> Directory<F> {
    #[must_use]
    pub fn new(shelves: Vec<Shelf<F>>) -> Self {
        let ranks = shelves
            .iter()
            .enumerate()
            .map(|(rank, shelf)| (shelf.number, rank))
            .collect();
        Self {
            shelves: Pages::from(shelves),
            ranks,
        }
    }

    #[must_use]
    pub const fn shelves(&self) -> &Pages<Shelf<F>> {
        &self.shelves
    }

    pub fn find(&self, name: &F::Name) -> Result<Inc, Error> {
        let at = self
            .shelves
            .partition_point(|shelf| shelf.first.order(name) != Ordering::Greater);
        self.shelves
            .get(at.saturating_sub(1))
            .map(|shelf| shelf.number)
            .ok_or_else(unshelved)
    }

    pub fn shelf(&mut self, number: Inc, change: impl FnOnce(&mut Shelf<F>)) -> Result<(), Error> {
        let rank = self.ranks.get(&number).copied().ok_or_else(unshelved)?;
        self.shelves.update(rank, change).ok_or_else(unshelved)
    }

    #[must_use]
    pub fn get(&self, number: Inc) -> Option<&Shelf<F>> {
        self.shelves.get(*self.ranks.get(&number)?)
    }

    #[must_use]
    pub fn next(&self, number: Inc) -> Option<&Shelf<F>> {
        let rank = self.ranks.get(&number)?;
        self.shelves.get(rank + 1)
    }

    pub fn seat(&mut self, mut seats: Seats<F>) -> Result<(), Error> {
        if seats.after.is_empty() {
            return if seats.made.is_empty() {
                Ok(())
            } else {
                Err(unshelved())
            };
        }
        let Some(first) = seats
            .after
            .keys()
            .filter_map(|number| self.ranks.get(number).copied())
            .min()
        else {
            return Err(unshelved());
        };
        let rest = self.shelves.split_off(first);
        let mut stack = Vec::new();
        for shelf in &rest {
            stack.push(shelf.clone());
            while let Some(shelf) = stack.pop() {
                for number in seats.after.remove(&shelf.number).unwrap_or_default() {
                    stack.push(seats.made.remove(&number).ok_or_else(unshelved)?);
                }
                self.shelves.push(shelf);
            }
        }
        if !seats.after.is_empty() || !seats.made.is_empty() {
            return Err(unshelved());
        }
        let ranks = self.ranks.changed();
        for (rank, shelf) in self.shelves.range(first..self.shelves.len()).enumerate() {
            ranks.insert(shelf.number, first + rank);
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

pub struct Seats<F> {
    made: Chosen<Inc, Shelf<F>>,
    after: Chosen<Inc, Vec<Inc>>,
}

impl<F> Default for Seats<F> {
    fn default() -> Self {
        Self {
            made: Chosen::default(),
            after: Chosen::default(),
        }
    }
}

impl<F: Edge + Clone> Seats<F> {
    pub fn split(&mut self, number: Inc, made: Shelf<F>) {
        self.after.entry(number).or_default().push(made.number);
        self.made.insert(made.number, made);
    }

    pub fn shelf(
        &mut self,
        directory: &mut Directory<F>,
        number: Inc,
        change: impl FnOnce(&mut Shelf<F>),
    ) -> Result<(), Error> {
        match self.made.get_mut(&number) {
            Some(made) => {
                change(made);
                Ok(())
            }
            None => directory.shelf(number, change),
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unshelved() -> Error {
    Error::mismatch("a directory holds no chunk")
}
