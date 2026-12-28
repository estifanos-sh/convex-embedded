use std::cmp::Ordering;
use std::sync::Arc;

use value::Value;

use crate::Values;
use crate::error::Error;
use crate::schema::Kind;

use super::super::directory::Seats;
use super::super::keyed::{Act, Plan, Shelf, Slot, Slots, least, plan};
use super::super::op::Op;
use super::super::rank::Rank;
use super::{Doc, Fold, Inc, Split, Touch, Touched, unkinded};

#[cold]
#[optimize(size)]
#[inline(never)]
fn unfiled() -> Error {
    Error::mismatch("a keyed chunk the fold read")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsummed() -> Error {
    Error::mismatch("a count's entry that is not an integer sum within 64 bits")
}

impl Fold<'_> {
    /// docs/spec/fields/conflicts.yaml, Framed
    pub(super) fn entry_op(&mut self, op: &Op) -> Result<(), Error> {
        let Op::Keyed {
            item: None,
            path,
            edit,
        } = op
        else {
            return Err(unkinded(self.content));
        };
        let plan = plan(self.kind, path, edit)?;
        let rank = self.rank.map(|rank| rank.at(self.op));
        let mut docs = std::mem::take(&mut self.docs);
        let judged = Judged::of(&plan, rank.as_ref(), &mut |name| {
            Ok(self.file(name, &mut docs)?.slot(name).map(floor))
        })?;
        let aim = match &self.applied {
            Some(_) => plan.aim().cloned(),
            None => None,
        };
        let was = match &aim {
            Some(name) => self.filed(name)?.get(name).cloned(),
            None => None,
        };
        if judged.admitted {
            self.act(plan, rank, judged.over, &mut docs)?;
        } else {
            self.blocked += 1;
        }
        if let Some(name) = aim {
            let changed = changed(was.as_ref(), self.filed(&name)?.get(&name));
            self.ran(op, judged.whole && changed);
            self.floors(judged.floored);
        }
        self.tally(&mut docs);
        self.docs = docs;
        Ok(())
    }

    fn act(
        &mut self,
        plan: Plan<'_>,
        rank: Option<Rank>,
        over: Option<Rank>,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        for (name, head) in plan.heads {
            self.trace_name(&name, Touch::Read);
            let number = self.directory.find(&name)?;
            let slots = self.load_slots(number, docs)?;
            if slots.get(&name).is_none() && slots.reach(name, head) {
                self.restocked.insert(number);
            }
        }
        match plan.act {
            Act::Put(name, value) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if slots.put(name, value.clone(), rank) {
                    self.restocked.insert(number);
                }
            }
            Act::Sum(name, difference) | Act::Over(name, difference, _) => {
                self.trace_name(&name, Touch::Sum);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if summed(slots, name, difference, over)? {
                    self.restocked.insert(number);
                }
            }
            Act::Take(name) => {
                self.trace_name(&name, Touch::Put);
                let number = self.directory.find(&name)?;
                let slots = self.load_slots(number, docs)?;
                if slots.take(&name, rank) {
                    self.restocked.insert(number);
                }
            }
            Act::Strip(prefix) => self.strip(prefix, rank, docs)?,
            Act::None => {}
        }
        Ok(())
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    fn strip(
        &mut self,
        prefix: Arc<[u8]>,
        rank: Option<Rank>,
        docs: &mut Touched,
    ) -> Result<(), Error> {
        self.trace(Doc::Scan);
        let first = self.directory.find(&prefix)?;
        let head = self.load_slots(first, docs)?.get(&prefix).cloned();
        let mut standing = 0;
        let mut above = Vec::new();
        let mut next = Some(first);
        let mut lacking = None;
        while let Some(number) = next {
            next = self.directory.after(number, &prefix);
            let slots = match self.load_slots(number, docs) {
                Err(error @ Error::Absent(_)) => {
                    lacking.get_or_insert(error);
                    continue;
                }
                slots => slots?,
            };
            let (taken, left) = slots.strip(&prefix, rank.as_ref(), &mut above);
            if taken > 0 {
                self.restocked.insert(number);
            }
            standing += left;
        }
        if let Some(error) = lacking {
            return Err(error);
        }
        if let Some(rank) = rank {
            let kept = if standing > 0 { head.as_ref() } else { None };
            if self
                .load_slots(first, docs)?
                .marked(prefix, rank, true, kept)
            {
                self.restocked.insert(first);
            }
        }
        Ok(())
    }

    pub(super) fn item_kind(&self) -> Result<&Kind, Error> {
        match self.kind {
            Kind::List(item) | Kind::Tree(item) => Ok(item),
            _ => Err(unkinded(self.content)),
        }
    }

    /// docs/spec/fields/log.yaml, Keeps
    fn filed(&mut self, name: &[u8]) -> Result<&Slots, Error> {
        let number = self.directory.find(name)?;
        self.slots
            .peek(number, &mut self.reads, &mut || self.reader.slots(number))
    }

    fn file(&mut self, name: &[u8], docs: &mut Touched) -> Result<&mut Slots, Error> {
        let number = self.directory.find(name)?;
        self.load_slots(number, docs)
    }

    fn load_slots(&mut self, number: Inc, docs: &mut Touched) -> Result<&mut Slots, Error> {
        docs.insert(Doc::Slots(number));
        self.trace(Doc::Slots(number));
        self.slots
            .take(number, &mut self.reads, &mut || self.reader.slots(number))
    }

    pub(super) fn restock(
        &mut self,
        split: &mut Split<'_>,
        version: u32,
        splits: &mut usize,
        out: &mut Vec<Slots>,
    ) -> Result<(), Error> {
        let mut queue = std::mem::take(&mut self.slots.order);
        queue.retain(|number| self.restocked.contains(number));
        let mut seats = Seats::default();
        while let Some(number) = queue.pop() {
            let Some(mut slots) = self.slots.remove(number) else {
                continue;
            };
            if slots.entries.len() >= 2
                && let Some(next) = split.past(|| Ok(slots.measured()))?
            {
                let half = slots.entries.split_off(slots.entries.len() / 2);
                let low = slots.entries.last().ok_or_else(unfiled)?;
                let high = half.first().ok_or_else(unfiled)?;
                let first = least(&low.name, &high.name);
                *next += 1;
                seats.split(
                    number,
                    Shelf {
                        number: *next,
                        first,
                        version,
                        entries: 0,
                    },
                );
                *splits += 1;
                queue.push(number);
                queue.push(*next);
                self.slots.insert(
                    *next,
                    Slots {
                        number: *next,
                        entries: half,
                    },
                );
                self.slots.insert(number, slots);
                continue;
            }
            let entries = u32::try_from(slots.entries.len()).unwrap_or(u32::MAX);
            seats.shelf(&mut self.directory, number, |held| {
                held.version = version;
                held.entries = entries;
            })?;
            out.push(slots);
        }
        self.directory.seat(seats)?;
        self.slots.order = queue;
        Ok(())
    }
}

/// docs/spec/fields/conflicts.yaml, Framed; docs/spec/fields/log.yaml, Keeps
pub(super) struct Judged {
    admitted: bool,
    pub(super) floored: bool,
    pub(super) whole: bool,
    /// docs/spec/fields/conflicts.yaml, Framed
    over: Option<Rank>,
}

type Floor = (Option<Rank>, bool);

type Floors<'a> = dyn FnMut(&[u8]) -> Result<Option<Floor>, Error> + 'a;

const fn floor(slot: &Slot) -> Floor {
    (slot.floor, slot.strip)
}

impl Judged {
    fn of(plan: &Plan<'_>, rank: Option<&Rank>, floors: &mut Floors<'_>) -> Result<Self, Error> {
        const REFUSED: Judged = Judged {
            admitted: false,
            floored: true,
            whole: false,
            over: None,
        };
        const FREE: Judged = Judged {
            admitted: true,
            floored: false,
            whole: true,
            over: None,
        };
        // docs/spec/fields/conflicts.yaml, Framed
        let Some(rank) = rank.filter(|_| !matches!(plan.act, Act::Sum(..))) else {
            return Ok(FREE);
        };
        let over = matches!(plan.act, Act::Over(..));
        let mut above = None;
        for (name, _) in &plan.heads {
            if let Some((floor, true)) = floors(name)? {
                if !over && !rank.admits(floor.as_ref()) {
                    return Ok(REFUSED);
                }
                above = above.max(rank.standing(floor.as_ref()));
            }
        }
        let Some(name) = plan.act.name() else {
            return Ok(FREE);
        };
        let floor = floors(name)?.and_then(|(floor, _)| floor);
        // docs/spec/fields/conflicts.yaml, Framed
        if let Act::Over(.., stated) = plan.act {
            if !rank.covers(stated.as_ref()) {
                return Ok(REFUSED);
            }
            let standing = above.max(rank.standing(floor.as_ref()));
            return Ok(match rank.standing(stated.as_ref()).cmp(&standing) {
                Ordering::Less => REFUSED,
                Ordering::Greater if rank.moves(floor.as_ref()) => Self {
                    floored: true,
                    over: stated,
                    ..FREE
                },
                Ordering::Greater | Ordering::Equal => FREE,
            });
        }
        if !rank.admits(floor.as_ref()) {
            return Ok(REFUSED);
        }
        let moves = rank.moves(floor.as_ref());
        let strips = matches!(plan.act, Act::Strip(_));
        Ok(Self {
            floored: strips || moves,
            whole: !strips || moves,
            ..FREE
        })
    }
}

/// docs/spec/fields/conflicts.yaml, Framed, Exact
fn summed(
    slots: &mut Slots,
    name: Arc<[u8]>,
    difference: i64,
    over: Option<Rank>,
) -> Result<bool, Error> {
    let held = match slots.get(&name).filter(|_| over.is_none()) {
        None => 0,
        Some(Value::Int64(held)) => *held,
        Some(_) => return Err(unsummed()),
    };
    let sum = held.checked_add(difference).ok_or_else(unsummed)?;
    Ok(slots.put(name, Value::Int64(sum), over))
}

/// docs/spec/fields/log.yaml, Keeps
pub(super) fn changed(was: Option<&Value>, now: Option<&Value>) -> bool {
    match (was, now) {
        (None, None) => false,
        (Some(was), Some(now)) => !Values::same(was, now),
        _ => true,
    }
}

/// docs/spec/fields/conflicts.yaml, Framed; docs/spec/fields/log.yaml, Keeps
pub(super) fn apply(
    slots: &mut Slots,
    plan: Plan<'_>,
    rank: Option<Rank>,
    following: bool,
) -> Result<(Judged, bool), Error> {
    let judged = Judged::of(&plan, rank.as_ref(), &mut |name| {
        Ok(slots.slot(name).map(floor))
    })?;
    if !judged.admitted {
        return Ok((judged, false));
    }
    let aim = if following { plan.aim().cloned() } else { None };
    let was = aim.as_ref().and_then(|name| slots.get(name)).cloned();
    for (name, head) in plan.heads {
        if slots.get(&name).is_none() {
            slots.reach(name, head);
        }
    }
    match plan.act {
        Act::Put(name, value) => {
            slots.put(name, value.clone(), rank);
        }
        Act::Sum(name, difference) | Act::Over(name, difference, _) => {
            summed(slots, name, difference, judged.over)?;
        }
        Act::Take(name) => {
            slots.take(&name, rank);
        }
        Act::Strip(prefix) => {
            let head = slots.get(&prefix).cloned();
            let (_, left) = slots.strip(&prefix, rank.as_ref(), &mut Vec::new());
            if let Some(rank) = rank {
                let head = if left > 0 { head.as_ref() } else { None };
                slots.marked(prefix, rank, true, head);
            }
        }
        Act::None => {}
    }
    let now = aim.as_ref().and_then(|name| slots.get(name));
    Ok((judged, changed(was.as_ref(), now)))
}
