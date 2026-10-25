//! What an order-tree node knows of its subtree: counts and maxima that a
//! descent prunes by, and the lazy tags a range write leaves on the O(log n) nodes covering it.
//! A child's lazy tags live on its entry in its parent page, so pushing them one level down
//! rewrites only the page a path already rewrites.

use super::run::Run;
use super::tag::Tag;

/// A subtree's annotations, with every lazy tag on its own entry and below applied.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Summary {
    pub total: u64,
    pub visible: u64,
    pub undropped: u64,
    /// The newest placement seq among the visible items, 0 when none.
    pub newest: u64,
    /// The newest placement seq among all items, 0 when none: what an entry placed before it may
    /// not take (`Text::apply`).
    pub latest: u64,
    /// The oldest placement seq among the undropped items, `u64::MAX` when none: a placement
    /// descends only where an item every base at or past it knows stands (`Integrate::place`).
    pub earliest: u64,
    /// The least depth of a run's first item, `u32::MAX` when empty.
    pub depth: u32,
    /// The newest drop seq among the dropped items, 0 when none.
    pub dropped: u64,
    /// The newest seq that took an item out, 0 when none.
    pub removed: u64,
    /// The least seq a dropped run waits for before a purge may take it: its drop or its `named`
    /// watermark, the later; `u64::MAX` when none is dropped. A purge at a pin descends only
    /// where one is ready.
    pub waits: u64,
    /// A floor below which no tombstone a drop may take lies: each undropped item taken out
    /// waits for the seq that took it out and its `named` watermark, the later; `u64::MAX` when
    /// none is taken out. A pending delete or retraction lowers it to its own seq, so it may be
    /// below what the items wait for, never above: a drop's walk enters only subtrees it admits.
    pub due: u64,
}

/// Tags pending over a whole subtree.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Lazy {
    /// A delete covering the subtree; combined by the oldest, which is the one that took each
    /// covered item out.
    pub delete: Option<Tag>,
    /// A retraction covering the subtree; combined by the newest.
    pub retract: Option<Tag>,
    pub named: u64,
    pub shift: i64,
}

impl Summary {
    pub const EMPTY: Self = Self {
        total: 0,
        visible: 0,
        undropped: 0,
        newest: 0,
        latest: 0,
        earliest: u64::MAX,
        depth: u32::MAX,
        dropped: 0,
        removed: 0,
        waits: u64::MAX,
        due: u64::MAX,
    };

    #[must_use]
    pub fn of(run: &Run) -> Self {
        let len = u64::from(run.len);
        let visible = run.visible();
        Self {
            total: len,
            visible: if visible { len } else { 0 },
            undropped: if run.dropped.is_some() { 0 } else { len },
            newest: if visible { run.tag(run.len - 1).seq } else { 0 },
            latest: run.tag(run.len - 1).seq,
            earliest: if run.dropped.is_some() {
                u64::MAX
            } else {
                run.tag(0).seq
            },
            depth: run.depth,
            dropped: run.dropped.unwrap_or(0),
            removed: run.removed(),
            waits: run
                .dropped
                .map_or(u64::MAX, |dropped| dropped.max(run.named)),
            due: match (run.dropped, run.taken()) {
                (None, Some(taken)) if !visible => taken.max(run.named),
                _ => u64::MAX,
            },
        }
    }

    pub fn add(&mut self, other: &Self) {
        self.total += other.total;
        self.visible += other.visible;
        self.undropped += other.undropped;
        self.newest = self.newest.max(other.newest);
        self.latest = self.latest.max(other.latest);
        self.earliest = self.earliest.min(other.earliest);
        self.depth = self.depth.min(other.depth);
        self.dropped = self.dropped.max(other.dropped);
        self.removed = self.removed.max(other.removed);
        self.waits = self.waits.min(other.waits);
        self.due = self.due.min(other.due);
    }

    #[must_use]
    pub fn sum<'a>(parts: impl Iterator<Item = &'a Self>) -> Self {
        let mut out = Self::EMPTY;
        for part in parts {
            out.add(part);
        }
        out
    }

    /// The summary once `lazy` covers the subtree.
    #[must_use]
    pub fn under(mut self, lazy: &Lazy) -> Self {
        if let Some(tag) = lazy.delete {
            self.removed = if self.visible > 0 || (self.removed == 0 && self.total > 0) {
                tag.seq
            } else {
                self.removed.min(tag.seq)
            };
        }
        if self.undropped > 0 {
            for tag in [lazy.delete, lazy.retract].into_iter().flatten() {
                self.due = self.due.min(tag.seq);
            }
        }
        if lazy.delete.is_some() || lazy.retract.is_some() {
            self.visible = 0;
            self.newest = 0;
        }
        if self.depth != u32::MAX {
            self.depth = shifted(self.depth, lazy.shift);
        }
        if self.waits != u64::MAX {
            self.waits = self.waits.max(lazy.named);
        }
        if self.due != u64::MAX {
            self.due = self.due.max(lazy.named);
        }
        self
    }
}

fn shifted(depth: u32, shift: i64) -> u32 {
    u32::try_from(i64::from(depth) + shift).unwrap_or(0)
}

impl Lazy {
    #[must_use]
    pub fn empty(&self) -> bool {
        *self == Self::default()
    }

    /// `outer` applied over this one: the two as one pending tag.
    pub fn absorb(&mut self, outer: &Self) {
        self.delete = oldest(self.delete, outer.delete);
        self.retract = self.retract.max(outer.retract);
        self.named = self.named.max(outer.named);
        self.shift += outer.shift;
    }

    pub fn apply(&self, run: &mut Run) {
        // A tag pending over a run is older than no delete under it: a write below it pushes
        // it down first. So it takes out only what nothing took out yet.
        if run.deleted.is_none() {
            run.deleted = self.delete;
            run.slope = 0;
        } else if run.slope == 0 {
            run.deleted = oldest(run.deleted, self.delete);
        }
        if self.retract.is_some() && run.retracted() < self.retract {
            run.extra().branch().retracted = self.retract;
        }
        run.named = run.named.max(self.named);
        run.depth = shifted(run.depth, self.shift);
    }
}

fn oldest(a: Option<Tag>, b: Option<Tag>) -> Option<Tag> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, None) => a,
        (None, b) => b,
    }
}

impl Summary {
    pub fn write(&self, out: &mut value::Writer) {
        out.u64(self.total);
        out.u64(self.visible);
        out.u64(self.undropped);
        out.u64(self.newest);
        out.u64(self.latest);
        out.u64(self.earliest.wrapping_add(1));
        out.u32(self.depth);
        out.u64(self.dropped);
        out.u64(self.removed);
        out.u64(if self.waits == u64::MAX {
            0
        } else {
            self.waits
        });
        out.u64(if self.due == u64::MAX { 0 } else { self.due });
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            total: reader.u64()?,
            visible: reader.u64()?,
            undropped: reader.u64()?,
            newest: reader.u64()?,
            latest: reader.u64()?,
            earliest: reader.u64()?.wrapping_sub(1),
            depth: reader.u32()?,
            dropped: reader.u64()?,
            removed: reader.u64()?,
            waits: match reader.u64()? {
                0 => u64::MAX,
                waits => waits,
            },
            due: match reader.u64()? {
                0 => u64::MAX,
                due => due,
            },
        })
    }
}

impl Lazy {
    pub fn write(&self, out: &mut value::Writer) {
        out.option(self.delete.as_ref(), &mut |out, held| held.write(out));
        out.option(self.retract.as_ref(), &mut |out, held| held.write(out));
        out.u64(self.named);
        out.i64(self.shift);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            delete: reader.option(&mut |reader| Tag::read(reader))?,
            retract: reader.option(&mut |reader| Tag::read(reader))?,
            named: reader.u64()?,
            shift: reader.i64()?,
        })
    }
}

impl crate::tree::Total for Summary {
    const ZERO: Self = Self::EMPTY;

    fn add(&mut self, other: &Self) {
        Self::add(self, other);
    }

    fn items(&self) -> u64 {
        self.total
    }
}

impl crate::tree::Tag<Run> for Lazy {
    fn empty(&self) -> bool {
        Self::empty(self)
    }

    fn absorb(&mut self, outer: &Self) {
        Self::absorb(self, outer);
    }

    fn apply(&self, unit: &mut Run) {
        Self::apply(self, unit);
    }

    fn under(&self, sum: Summary) -> Summary {
        sum.under(self)
    }
}
