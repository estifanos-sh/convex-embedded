use sequence::fold::{Frontier, Row};
use sequence::{WRITER, Writer};
use value::{Reader, Refusal, Writer as Bytes};

/// docs/spec/fields/log.yaml, Cursor
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub ts: i64,
    pub seq: i64,
}

fn write_frontier(out: &mut Bytes, frontier: &Frontier) {
    out.count(frontier.entries().len());
    for (writer, counter) in frontier.entries() {
        out.raw(&writer.0);
        out.u64(*counter);
    }
}

fn read_frontier(reader: &mut Reader<'_>) -> Result<Frontier, Refusal> {
    let count = reader.count()?;
    let mut known = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        let writer = Writer(reader.array::<WRITER>()?);
        known.push((writer, reader.u64()?));
    }
    Ok(Frontier::new(known))
}

/// A followed field as the device keeps it: the arrival ordinal its next row takes, the cursor its feed stands at, what it holds of each writer, what the row renders
/// of each, and whether it has landed: its document is then what its fold renders.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Meta {
    pub(crate) next: u64,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) known: Frontier,
    pub(crate) ground: Ground,
    /// docs/spec/fields/log.yaml, Unrendered: while rows wait unrendered, the frontier the
    /// document last rendered.
    pub(crate) rendered: Option<Frontier>,
    /// docs/spec/fields/log.yaml, Unrendered: while the field's row waits, the bound its fields
    /// render at and how far this field's tail has read toward it.
    pub(crate) round: Option<Round>,
    /// docs/spec/fields/log.yaml, Unrendered: while the row waits, the pages this field took
    /// from the first that holds a row the device holds pending, kept unfiled until it renders.
    pub(crate) window: Option<Window>,
    /// docs/spec/fields/merge.yaml, Holds: the transition the row last rendered through, which a
    /// held field's chunk answer at a later one waits for the row to reach.
    pub(crate) read: Option<i64>,
    /// docs/spec/fields/base.yaml, Landed: the landing the store stood at when the document last
    /// showed what the fold renders.
    pub(crate) shown: u64,
    /// docs/spec/sync/reclaim.yaml, Reclaimed
    pub(crate) stood: Vec<(Writer, u64)>,
    /// docs/spec/sync/reclaim.yaml, Filed
    pub(crate) passed: Option<(Writer, u64)>,
    /// docs/spec/sync/reclaim.yaml, Spent: each spend's writer, counter and ordinal.
    pub(crate) spent: Vec<(Writer, u64, u64)>,
    /// docs/spec/fields/log.yaml, Spent: each row the log never holds, with the writer's row
    /// before it, which a fall passes it to ([`Meta::fall`]), kept until the feed passes a later
    /// row of its writer.
    pub(crate) unlogged: Vec<(Writer, u64, u64)>,
    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) retired: Option<Retired>,
    /// docs/spec/fields/log.yaml, Born: the digest of the value a row this device inserted held,
    /// whose seed the field's log stands on here, carried by each record of the field until an
    /// answer folds one or the feed brings the deployment's first row.
    pub(crate) seed: Option<String>,
}

/// docs/spec/fields/log.yaml, Unrendered: a waiting row's bound, the one every one of its
/// fields is read through, `None` where its tails name none (a feed handed outside a read).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Round {
    pub(crate) bound: Option<i64>,
    pub(crate) reach: Reach,
}

/// docs/spec/fields/log.yaml, Unrendered: the pages a field's window keeps, `pages` of them, and
/// each writer's last row among them, which the next page's rows are read past.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Window {
    pub(crate) pages: u64,
    pub(crate) known: Frontier,
}

/// How far a field of a waiting row has read toward the row's bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// No tail of the field came since the row began waiting.
    Unread,
    /// Its tail came and stopped short of the bound.
    Short,
    /// Its tail ended at the bound.
    Reached,
}

impl Reach {
    const fn tag(self) -> u64 {
        match self {
            Self::Unread => 0,
            Self::Short => 1,
            Self::Reached => 2,
        }
    }
}

/// docs/spec/sync/reclaim.yaml, Rotate
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Retired {
    pub(crate) through: u64,
    pub(crate) writers: Vec<(Writer, u64)>,
}

/// docs/spec/fields/base.yaml, Landed; docs/spec/fields/log.yaml, Unlanded
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Ground {
    #[default]
    Followed,
    Unlanded(Unlanded),
    Landed,
}

/// docs/spec/fields/log.yaml, Unlanded: writes of a field whose log the device does not hold.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unlanded {
    pub(crate) base: String,
    pub(crate) grant: Grant,
    pub(crate) next: u64,
    pub(crate) opened: bool,
}

/// The record one unlanded write stands for, and where its ids start within the record's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Typed {
    pub(crate) mutation_id: String,
    pub(crate) offset: u64,
    pub(crate) digest: String,
}

impl Typed {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.mutation_id);
        out.u64(self.offset);
        out.str(&self.digest);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let mutation_id = reader.str()?;
        let offset = reader.u64()?;
        let digest = reader.str()?;
        reader.finish()?;
        Ok(Self {
            mutation_id,
            offset,
            digest,
        })
    }
}

impl Meta {
    pub(crate) const fn landed(&self) -> bool {
        matches!(self.ground, Ground::Landed)
    }

    pub(crate) const fn unlanded(&self) -> Option<&Unlanded> {
        match &self.ground {
            Ground::Unlanded(unlanded) => Some(unlanded),
            Ground::Followed | Ground::Landed => None,
        }
    }

    pub(crate) const fn unlanded_mut(&mut self) -> Option<&mut Unlanded> {
        match &mut self.ground {
            Ground::Unlanded(unlanded) => Some(unlanded),
            Ground::Followed | Ground::Landed => None,
        }
    }

    pub(crate) fn into_unlanded(self) -> Option<Unlanded> {
        match self.ground {
            Ground::Unlanded(unlanded) => Some(unlanded),
            Ground::Followed | Ground::Landed => None,
        }
    }

    /// docs/spec/fields/base.yaml, Landed: answers the writes made before it landed.
    pub(crate) fn land(&mut self) -> Option<Unlanded> {
        match std::mem::replace(&mut self.ground, Ground::Landed) {
            Ground::Unlanded(unlanded) => Some(unlanded),
            Ground::Followed | Ground::Landed => None,
        }
    }

    /// docs/spec/fields/log.yaml, Unrendered: the last row of `writer` the field holds left the
    /// fold, so what the field knows and its document last rendered of the writer fall to
    /// `below`, the writer's row before it, past each row before that the log never holds to the
    /// row before that one (`lean/Embedded/Snapshot.lean`, `fall_unrefused`), so neither names a
    /// row the log never holds (Stated); a row of the writer filed again past that waits for the
    /// row's round (`meet_readmits_nothing`).
    pub(crate) fn fall(&mut self, writer: Writer, below: u64) {
        let below = self.below(&writer, below);
        if self.known.get(&writer) > below {
            self.known = Frontier::new(
                self.known
                    .entries()
                    .iter()
                    .map(|(by, counter)| (*by, if *by == writer { below } else { *counter }))
                    .filter(|(_, counter)| *counter > 0)
                    .collect(),
            );
        }
        if let Some(rendered) = &mut self.rendered
            && rendered.get(&writer) > below
        {
            *rendered = Frontier::new(
                rendered
                    .entries()
                    .iter()
                    .map(|(by, counter)| (*by, if *by == writer { below } else { *counter }))
                    .collect(),
            );
        }
    }

    /// docs/spec/fields/log.yaml, Spent: `writer`'s row `below`, or past it and each row before it
    /// the log never holds to the row before them all: the highest row of the writer at or below
    /// `below` the log holds (`fall_unrefused`). Each step falls strictly, so the walk ends.
    pub(crate) fn below(&self, writer: &Writer, mut below: u64) -> u64 {
        while let Some((_, _, before)) = self
            .unlogged
            .iter()
            .find(|(by, counter, before)| by == writer && *counter == below && *before < below)
        {
            below = *before;
        }
        below
    }

    /// docs/spec/fields/log.yaml, Spent: `writer`'s row `counter`, whose row before it is `below`,
    /// left the fold and the log never holds it: where it is the writer's last row the field
    /// knows, the field falls below it ([`Meta::fall`]); either way it is kept, for a later row's
    /// fall to pass and for a placed row standing on it to wait on its own row's answer. A row
    /// before it is below it, whatever a malformed frontier names.
    pub(crate) fn unlog(&mut self, writer: Writer, counter: u64, below: u64) {
        let below = below.min(counter.saturating_sub(1));
        if self.known.get(&writer) == counter {
            self.fall(writer, below);
        }
        self.unlogged.push((writer, counter, below));
    }

    /// docs/spec/fields/log.yaml, Spent: whether `writer`'s row `counter` is one the log never
    /// holds, kept since it left.
    pub(crate) fn unlogs(&self, writer: &Writer, counter: u64) -> bool {
        self.unlogged
            .iter()
            .any(|(by, at, _)| by == writer && *at == counter)
    }

    /// docs/spec/sync/reclaim.yaml, Filed
    pub(crate) fn stood(&self, writer: &Writer) -> Option<u64> {
        self.stood
            .iter()
            .find(|(by, _)| by == writer)
            .map(|(_, counter)| *counter)
    }

    pub(crate) fn filed(&self, writer: &Writer) -> u64 {
        self.passed
            .filter(|(passed, _)| passed == writer)
            .map_or_default(|(_, counter)| counter)
    }

    /// docs/spec/sync/reclaim.yaml, Filed, Spent: the feed passed `writer`'s row at `counter`.
    pub(crate) fn pass(&mut self, own: Option<Writer>, writer: Writer, counter: u64) {
        let tracked = self.passed.is_some_and(|(passed, _)| passed == writer);
        if own == Some(writer) || tracked {
            let filed = self.filed(&writer).max(counter);
            self.passed = Some((writer, filed));
        }
        if let Some(retired) = &mut self.retired {
            for (by, passed) in &mut retired.writers {
                if *by == writer {
                    *passed = counter.max(*passed);
                }
            }
        }
        self.known.raise(writer, counter);
        self.unlogged
            .retain(|(by, at, _)| *by != writer || *at > counter);
        let current = own == Some(writer);
        self.spent.retain(|(spent, at, _)| {
            if *spent == writer {
                *at > counter
            } else {
                !current
            }
        });
    }

    /// docs/spec/sync/reclaim.yaml, Rotate
    pub(crate) fn after(&self, own: Option<Writer>, row: &Row) -> Frontier {
        match &self.retired {
            Some(retired) if own == Some(row.writer) && row.counter <= retired.through => {
                Frontier::new(
                    retired
                        .writers
                        .iter()
                        .filter(|(writer, passed)| *passed > row.frontier.get(writer))
                        .copied()
                        .collect(),
                )
            }
            _ => Frontier::default(),
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.next);
        out.option(self.cursor.as_ref(), &mut |out, cursor| {
            out.i64(cursor.ts);
            out.i64(cursor.seq);
        });
        write_frontier(&mut out, &self.known);
        match &self.ground {
            Ground::Followed => out.u64(0),
            Ground::Unlanded(unlanded) => {
                out.u64(1);
                out.str(&unlanded.base);
                out.str(&unlanded.grant.cap);
                out.i64(unlanded.grant.up_to);
                out.u64(unlanded.next);
                out.bool(unlanded.opened);
            }
            Ground::Landed => out.u64(2),
        }
        out.option(self.rendered.as_ref(), &mut |out, rendered| {
            write_frontier(out, rendered);
        });
        out.option(self.round.as_ref(), &mut |out, round| {
            out.option(round.bound.as_ref(), &mut |out, bound| out.i64(*bound));
            out.u64(round.reach.tag());
        });
        out.u64(self.shown);
        out.count(self.stood.len());
        for (writer, counter) in &self.stood {
            out.raw(&writer.0);
            out.u64(*counter);
        }
        out.option(self.passed.as_ref(), &mut |out, (writer, counter)| {
            out.raw(&writer.0);
            out.u64(*counter);
        });
        out.count(self.spent.len());
        for (writer, counter, ordinal) in &self.spent {
            out.raw(&writer.0);
            out.u64(*counter);
            out.u64(*ordinal);
        }
        out.count(self.unlogged.len());
        for (writer, counter, below) in &self.unlogged {
            out.raw(&writer.0);
            out.u64(*counter);
            out.u64(*below);
        }
        out.option(self.retired.as_ref(), &mut |out, retired| {
            out.u64(retired.through);
            out.count(retired.writers.len());
            for (writer, passed) in &retired.writers {
                out.raw(&writer.0);
                out.u64(*passed);
            }
        });
        out.option(self.seed.as_ref(), &mut |out, seed| out.str(seed));
        out.option(self.read.as_ref(), &mut |out, read| out.i64(*read));
        out.option(self.window.as_ref(), &mut |out, window| {
            out.u64(window.pages);
            write_frontier(out, &window.known);
        });
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let next = reader.u64()?;
        let cursor = reader.option(&mut |reader| {
            Ok(Cursor {
                ts: reader.i64()?,
                seq: reader.i64()?,
            })
        })?;
        let known = read_frontier(&mut reader)?;
        let ground = match reader.tag(3)? {
            0 => Ground::Followed,
            1 => Ground::Unlanded(Unlanded {
                base: reader.str()?,
                grant: Grant {
                    cap: reader.str()?,
                    up_to: reader.i64()?,
                },
                next: reader.u64()?,
                opened: reader.bool()?,
            }),
            _ => Ground::Landed,
        };
        let rendered = reader.option(&mut read_frontier)?;
        let round = reader.option(&mut |reader| {
            Ok(Round {
                bound: reader.option(&mut |reader| reader.i64())?,
                reach: match reader.tag(3)? {
                    0 => Reach::Unread,
                    1 => Reach::Short,
                    _ => Reach::Reached,
                },
            })
        })?;
        let shown = reader.u64()?;
        let count = reader.count()?;
        let mut stood = Vec::with_capacity(count.min(16));
        for _ in 0..count {
            stood.push((Writer(reader.array::<WRITER>()?), reader.u64()?));
        }
        let passed =
            reader.option(&mut |reader| Ok((Writer(reader.array::<WRITER>()?), reader.u64()?)))?;
        let count = reader.count()?;
        let mut spent = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            spent.push((
                Writer(reader.array::<WRITER>()?),
                reader.u64()?,
                reader.u64()?,
            ));
        }
        let count = reader.count()?;
        let mut unlogged = Vec::with_capacity(count.min(16));
        for _ in 0..count {
            unlogged.push((
                Writer(reader.array::<WRITER>()?),
                reader.u64()?,
                reader.u64()?,
            ));
        }
        let retired = reader.option(&mut |reader| {
            let through = reader.u64()?;
            let count = reader.count()?;
            let mut writers = Vec::with_capacity(count.min(16));
            for _ in 0..count {
                writers.push((Writer(reader.array::<WRITER>()?), reader.u64()?));
            }
            Ok(Retired { through, writers })
        })?;
        let seed = reader.option(&mut |reader| reader.str())?;
        let read = reader.option(&mut |reader| reader.i64())?;
        let window = reader.option(&mut |reader| {
            Ok(Window {
                pages: reader.u64()?,
                known: read_frontier(reader)?,
            })
        })?;
        reader.finish()?;
        Ok(Self {
            next,
            cursor,
            known,
            ground,
            rendered,
            round,
            window,
            read,
            shown,
            stood,
            passed,
            spent,
            unlogged,
            retired,
            seed,
        })
    }
}

/// docs/spec/fields/log.yaml, Feed: the capability and bound a page's row carried for a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Grant {
    pub(crate) cap: String,
    pub(crate) up_to: i64,
}

impl Grant {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.cap);
        out.i64(self.up_to);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let cap = reader.str()?;
        let up_to = reader.i64()?;
        reader.finish()?;
        Ok(Self { cap, up_to })
    }
}

/// docs/spec/sync/pages.yaml, Paired: a grant a page handed over a pending row, and the base it came with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Kept {
    pub(crate) base: String,
    pub(crate) grant: Grant,
}

impl Kept {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.str(&self.base);
        out.str(&self.grant.cap);
        out.i64(self.grant.up_to);
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let base = reader.str()?;
        let cap = reader.str()?;
        let up_to = reader.i64()?;
        reader.finish()?;
        Ok(Self {
            base,
            grant: Grant { cap, up_to },
        })
    }
}

const SETTLED: u8 = 0;
const HELD: u8 = 1;
const SPENT: u8 = 2;

/// One row of a field's log as the device files it: settled, held until the log answers it, or
/// spent (docs/spec/fields/log.yaml, Refused).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Logged {
    Settled(Row, Frontier),
    Held(Row),
    Spent(Writer, u64),
}

/// What the revision of a row answered merged would name (docs/spec/fields/log.yaml, Flipped).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Deferred {
    pub(crate) mutation_id: String,
    pub(crate) time: f64,
}

impl Deferred {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.time.to_bits());
        out.raw(self.mutation_id.as_bytes());
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let time = f64::from_bits(reader.u64()?);
        let mutation_id = String::from_utf8_lossy(reader.rest()).into_owned();
        Ok(Self { mutation_id, time })
    }
}

/// docs/spec/fields/log.yaml, Owed
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Owed {
    pub(crate) replica: String,
    pub(crate) counter: u64,
}

impl Owed {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.counter);
        out.raw(self.replica.as_bytes());
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = reader.u64()?;
        let replica = std::str::from_utf8(reader.rest())
            .map_err(|_| reader.refusal_at(reader.at(), "a replica in UTF-8"))?
            .to_owned();
        Ok(Self { replica, counter })
    }
}

impl Logged {
    pub(crate) const fn dot(&self) -> (Writer, u64) {
        match self {
            Self::Settled(row, _) | Self::Held(row) => (row.writer, row.counter),
            Self::Spent(writer, counter) => (*writer, *counter),
        }
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        match self {
            Self::Settled(row, after) => {
                out.byte(SETTLED);
                write_frontier(&mut out, after);
                out.raw(&row.encode());
            }
            Self::Held(row) => {
                out.byte(HELD);
                out.raw(&row.encode());
            }
            Self::Spent(writer, counter) => {
                out.byte(SPENT);
                out.raw(&writer.0);
                out.u64(*counter);
            }
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        match reader.tag(3)? {
            0 => {
                let after = read_frontier(&mut reader)?;
                Ok(Self::Settled(Row::decode(reader.rest())?, after))
            }
            1 => Ok(Self::Held(Row::decode(reader.rest())?)),
            _ => {
                let writer = Writer(reader.array::<WRITER>()?);
                let counter = reader.u64()?;
                reader.finish()?;
                Ok(Self::Spent(writer, counter))
            }
        }
    }
}

/// The replica's writer and what its next record takes: its counter and its first clock, and the
/// counter a reclaim named, past which it rotates (docs/spec/sync/reclaim.yaml, Rotate); the
/// retired writer's counter the writer's push 0 is, where its rotation moved records to it
/// (docs/spec/sync/peers.yaml, Moved); the counters the store's earlier writers took, which every
/// frame of the writer's counts past (docs/spec/sync/peers.yaml, Stamp); the last landing a row
/// was filed at (docs/spec/fields/base.yaml, Landed); and the draw its frames go under, the fresh
/// writers the store drew after a cut, with `base` where the draw began, its frames numbered from
/// there (docs/spec/sync/reclaim.yaml, Fresh).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Replica {
    pub(crate) writer: Option<Writer>,
    pub(crate) next: u64,
    pub(crate) clock: u64,
    pub(crate) reclaimed: Option<u64>,
    pub(crate) from: Option<u64>,
    pub(crate) base: u64,
    pub(crate) landed: u64,
    pub(crate) draw: u64,
    pub(crate) drawn: u64,
}

impl Replica {
    /// docs/spec/sync/peers.yaml, Stamp: the numbering a writer that succeeds this one frames
    /// under: past every frame the store's writers took, under the next draw, where this one
    /// wrote any; the draw only grows for the store's author.
    pub(crate) fn redraw(&mut self) {
        if self.writer.is_some() {
            self.base += self.next;
            self.draw += 1;
            self.drawn = self.base;
        }
    }

    /// Its bytes in a buffer of their exact size: a store write keeps them without copying them
    /// into a smaller one.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut measured = Bytes::measure();
        self.write(&mut measured);
        let mut out = Bytes::with_capacity(measured.size());
        self.write(&mut out);
        out.finish()
    }

    fn write(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.u64(self.next);
        out.u64(self.clock);
        out.option(self.reclaimed.as_ref(), &mut |out, through| {
            out.u64(*through);
        });
        out.option(self.from.as_ref(), &mut |out, from| out.u64(*from));
        out.u64(self.base);
        out.u64(self.landed);
        out.u64(self.draw);
        out.u64(self.drawn);
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let writer = reader.option(&mut |reader| Ok(Writer(reader.array::<WRITER>()?)))?;
        let next = reader.u64()?;
        let clock = reader.u64()?;
        let reclaimed = reader.option(&mut |reader| reader.u64())?;
        let from = reader.option(&mut |reader| reader.u64())?;
        let base = reader.u64()?;
        let landed = reader.u64()?;
        let draw = reader.u64()?;
        let drawn = reader.u64()?;
        reader.finish()?;
        Ok(Self {
            writer,
            next,
            clock,
            reclaimed,
            from,
            base,
            landed,
            draw,
            drawn,
        })
    }
}

/// docs/spec/fields/log.yaml, Owed: a row as `embedded:pull` `owed` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unshown {
    pub field: String,
    pub replica: String,
    pub counter: u64,
    pub(crate) place: crate::keyspace::fields::FieldPlace,
    pub(crate) writer: Writer,
}

/// docs/spec/fields/log.yaml, Spent: another writer's row a member holds pending whose record a
/// verdict named rejected, as `embedded:pull` `spent` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub field: String,
    pub writer: String,
    pub counter: u64,
    pub(crate) place: crate::keyspace::fields::FieldPlace,
    pub(crate) dot: Writer,
}

/// A followed field as the driver subscribes to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Follow {
    pub table: String,
    pub row: String,
    pub field: String,
    pub name: String,
    pub cursor: Option<Cursor>,
    pub cap: Option<String>,
    pub up_to: Option<i64>,
    pub stand: Stand,
    /// docs/spec/fields/log.yaml, Unrendered: the field's row waits at a bound.
    pub waits: bool,
}

/// docs/spec/fields/base.yaml, Landed; docs/spec/fields/log.yaml, Unlanded
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    Followed,
    /// docs/spec/fields/log.yaml, Seeded
    Unlanded {
        opened: bool,
    },
    Landed,
}

impl Stand {
    #[must_use]
    pub const fn landed(self) -> bool {
        matches!(self, Self::Landed)
    }

    #[must_use]
    pub const fn unlanded(self) -> bool {
        matches!(self, Self::Unlanded { .. })
    }
}

/// docs/spec/fields/feeds.yaml, Tail
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Followed {
    pub reference: String,
    pub place: (String, String, String),
    pub cursor: Option<Cursor>,
    /// docs/spec/fields/log.yaml, Reread
    pub owed: bool,
    /// docs/spec/sync/pages.yaml, Closed: a device record of the field is unanswered or the
    /// deployment may not show a row of it (docs/spec/fields/log.yaml, Owed).
    pub pending: bool,
    /// docs/spec/fields/log.yaml, Unlanded, Unrendered: the bound its unlanded writes wait
    /// under, or its row's while the row waits.
    pub bound: Option<i64>,
}

/// One row of a feed's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct TailRow {
    pub row: Vec<u8>,
    pub refused: bool,
}

/// One field's feed answer (docs/spec/fields/log.yaml, Feed).
#[derive(Clone, Debug, PartialEq)]
pub struct Tail {
    pub rows: Vec<TailRow>,
    /// docs/spec/fields/log.yaml, Feed: how many of `rows` lie at or below `cursor`.
    pub prefix: usize,
    pub cursor: Option<Cursor>,
    pub more: bool,
}

/// What applying a feed's answer did.
#[derive(Clone, Debug, PartialEq)]
pub enum Fed {
    /// The answer holds a row of this replica's writer that its push has not answered, which it
    /// settles first: nothing was written, and the answer applies once `counter` is answered.
    Wait(u64),
    /// docs/spec/fields/log.yaml, Seeded: the row holds a value and the log no row; nothing lands
    /// until a push seeds it and a fresher page's capability reaches the row it seeds.
    Unseeded,
    /// docs/spec/fields/feeds.yaml, Tail
    Applied { moved: bool, stalled: bool },
}
