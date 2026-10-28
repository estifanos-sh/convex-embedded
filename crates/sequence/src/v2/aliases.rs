//! A field's reclaims (docs/spec/sync/reclaim.yaml, Aliases): each writer a reclaim retired, mapped
//! to the writer that holds its frame now, resolved as each pair is added so a read is one lookup
//! and never walks a chain. A run's author is read through it, so a reclaim moves no run: its cost
//! is its pairs, and the set is bounded by the reclaims the field has seen. A version's tops carry
//! it (`Roots`), so the head, every version and every snapshot hold the same. `count (from to)*`,
//! by `from`. `packages/embedded/src/sequence/v2/aliases.ts` is the same.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::id::{Writer, WRITER};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Aliases {
    held: Arc<BTreeMap<Writer, Writer>>,
}

impl Aliases {
    /// The heap the reclaims hold beside their own size: the map behind its count.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        crate::shared::ARC
            + size_of::<BTreeMap<Writer, Writer>>()
            + self.held.len() * 2 * size_of::<Writer>()
    }

    /// The writer that holds `writer`'s frame now: itself unless a reclaim retired it.
    #[must_use]
    pub fn of(&self, writer: Writer) -> Writer {
        self.held.get(&writer).copied().unwrap_or(writer)
    }

    /// These with `from` retired to `to`, every writer retired to `from` with it.
    #[must_use]
    pub fn add(&self, from: Writer, to: Writer) -> Self {
        let last = self.of(to);
        if last == from {
            return self.clone();
        }
        let mut held: BTreeMap<Writer, Writer> = self
            .held
            .iter()
            .map(|(retired, writer)| (*retired, if *writer == from { last } else { *writer }))
            .collect();
        held.insert(from, last);
        Self {
            held: Arc::new(held),
        }
    }

    pub fn write(&self, out: &mut value::Writer) {
        out.count(self.held.len());
        for (from, to) in self.held.iter() {
            out.raw(&from.0);
            out.raw(&to.0);
        }
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let count = reader.count()?;
        let mut held = BTreeMap::new();
        for _ in 0..count {
            let from = Writer(reader.array::<WRITER>()?);
            held.insert(from, Writer(reader.array::<WRITER>()?));
        }
        Ok(Self {
            held: Arc::new(held),
        })
    }
}
