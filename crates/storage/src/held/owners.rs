//! The writers a held field's own records stand under (docs/spec/sync/reclaim.yaml, Owners): the
//! one the device writes under now, and each one a fresh writer succeeded while the field still
//! holds records of it. A record is its writer's by its counter: a writer retires at a store's
//! open, before anything is written under the fresh one, so each retired writer's records are the
//! counters through its `through`, past the writer before it's, and every later one is the
//! current writer's.

use sequence::Writer;
use value::{Reader, Refusal, Writer as Bytes};

/// A writer a fresh one succeeded: its records run through `through`; `index` is the one the
/// field's dictionary gives it once an answer named it, and `held` the index the view holds its
/// items under until then, past every index the dictionary or a session gives
/// (docs/spec/sync/peers.yaml, Indexed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retired {
    pub writer: Writer,
    pub index: Option<u32>,
    pub held: u32,
    pub through: i64,
}

impl Retired {
    /// The index the view holds its items under.
    #[must_use]
    pub fn holds(&self) -> u32 {
        self.index.unwrap_or(self.held)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Owners {
    /// The writer the device writes under now, none before the field first wrote under one.
    pub writer: Option<Writer>,
    /// The writers it succeeded whose records the field still holds, oldest first.
    pub retired: Vec<Retired>,
}

/// The held index of the first retired writer, each later one a step below: past every session
/// member's (`session::index`) and below the current writer's unindexed `u32::MAX`.
pub(super) const RETIRED: u32 = u32::MAX - 1;

/// How many held indexes below [`RETIRED`] a retired writer may take, which no session member's
/// reaches.
pub(super) const RETIRING: u32 = 1 << 16;

impl Owners {
    /// The retired writer whose record `counter` is, none for the current writer's.
    #[must_use]
    pub fn of(&self, counter: i64) -> Option<&Retired> {
        self.retired
            .iter()
            .find(|retired| counter <= retired.through)
    }

    /// The writer record `counter` was written under.
    #[must_use]
    pub fn writer_of(&self, counter: i64) -> Option<Writer> {
        self.of(counter)
            .map(|retired| retired.writer)
            .or(self.writer)
    }

    /// The retired writer `writer`, if it is one.
    pub fn named(&mut self, writer: Writer) -> Option<&mut Retired> {
        self.retired
            .iter_mut()
            .find(|retired| retired.writer == writer)
    }

    /// The current writer retires with its records through `through`, under the dictionary's
    /// `index` where it gave one: the held index it takes, past every retired writer's.
    pub fn retire(&mut self, index: Option<u32>, through: i64) -> Option<Retired> {
        let writer = self.writer?;
        let held = self
            .retired
            .iter()
            .map(|retired| retired.held)
            .min()
            .map_or(RETIRED, |least| least.saturating_sub(1));
        let retired = Retired {
            writer,
            index,
            held,
            through,
        };
        self.retired.push(retired);
        Some(retired)
    }

    /// Whether any retired writer's items the view holds under an index the dictionary did not
    /// give: a record of the current writer naming one cannot go until a status or a chunk answer
    /// names it.
    #[must_use]
    pub fn unnamed(&self) -> bool {
        self.retired.iter().any(|retired| retired.index.is_none())
    }

    /// `opt(raw 16) uv(retired) (raw 16 opt(u32) u32 zig)*`
    pub fn encode(&self, out: &mut Bytes) {
        out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
        out.count(self.retired.len());
        for retired in &self.retired {
            out.raw(&retired.writer.0);
            out.option(retired.index.as_ref(), &mut |out, index| out.u32(*index));
            out.u32(retired.held);
            out.i64(retired.through);
        }
    }

    pub fn decode(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let writer = reader.option(&mut |reader| reader.array().map(Writer))?;
        let n = reader.count()?;
        let mut retired = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            retired.push(Retired {
                writer: Writer(reader.array()?),
                index: reader.option(&mut |reader| reader.u32())?,
                held: reader.u32()?,
                through: reader.i64()?,
            });
        }
        Ok(Self { writer, retired })
    }
}
