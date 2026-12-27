//! docs/spec/fields/kinds.yaml, Diff; docs/spec/fields/merge.yaml, Born

use value::{Reader, Value, Writer as Bytes};

use super::state::Work;
use super::wire::{Effect, Handed, Header, list, unknown, value, write_edits};
use crate::chunk::fold::segment;
use crate::chunk::items::ItemId;
use crate::chunk::key::{Author, Minter, Tie, Who};
use crate::error::Error;
use crate::fold::{By, Edited, Fold};

/// docs/spec/fields/kinds.yaml, Diff
pub(super) struct Correct {
    header: Header,
    by: By,
    counter: i64,
    sought: Sought,
}

/// docs/spec/fields/log.yaml, Intervals
pub(crate) enum Sought {
    Whole(Value),
    Windowed { written: Value, shown: Vec<Value> },
}

/// docs/spec/sync/peers.yaml, Indexed
struct Corrected {
    counter: i64,
    rows: Vec<Edited>,
    tie: Tie,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncounted() -> Error {
    Error::mismatch("a counter past its range")
}

/// docs/spec/sync/peers.yaml, Indexed
fn spelled(rows: &mut [Edited], own: Who) {
    let spell = |id: &mut ItemId| {
        if id.author.who() == own {
            id.author = Author::new(Who::OWN, id.author.minter());
        }
    };
    for edited in rows {
        for op in &mut edited.ops {
            op.ids(&mut |id| spell(id));
        }
        for key in &mut edited.address {
            if let Some(mut id) = key.strip_prefix('$').and_then(ItemId::decode) {
                spell(&mut id);
                *key = segment(id);
            }
        }
    }
}

impl Corrected {
    fn write(out: &mut Bytes, mut corrected: Self) -> Result<(), Error> {
        out.u64(u64::try_from(corrected.counter).map_err(|_| uncounted())?);
        write_edits(out, std::mem::take(&mut corrected.rows), corrected.tie)
    }
}

impl Correct {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let header = Header::read(reader)?;
        let minter = if reader.bool()? {
            Minter::Deployment
        } else {
            Minter::Device
        };
        let author = Author::new(Who::Index(reader.u32()?), minter);
        let tie = reader.u64()?;
        let counter = i64::try_from(reader.u64()?).map_err(|_| uncounted())?;
        let born = reader.bool()?;
        let sought = match reader.byte()? {
            0 => Sought::Whole(value(reader)?),
            1 => Sought::Windowed {
                written: value(reader)?,
                shown: list(reader, value)?,
            },
            _ => return Err(unknown()),
        };
        Ok(Self {
            header,
            by: By { author, tie, born },
            counter,
            sought,
        })
    }

    pub(super) fn answer(self, handed: Handed<'_>, out: &mut Bytes) -> Result<(), Error> {
        let mut docs = handed.of(&self.header.kind);
        let mut fold = Fold::new(self.header.field(Work::default()), &mut docs);
        let mut counter = self.counter;
        let (by, sought) = (self.by, &self.sought);
        let step = fold.correct(sought, by, &mut counter).map(|mut rows| {
            spelled(&mut rows, by.author.who());
            Effect::Moved(Corrected {
                counter,
                rows,
                tie: by.tie,
            })
        });
        Effect::of(step)?.write(out, Corrected::write)
    }
}
