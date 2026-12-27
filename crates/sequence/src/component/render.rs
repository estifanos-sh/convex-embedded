//! docs/spec/fields/log.yaml, Named

use std::collections::{BTreeMap, BTreeSet};

use value::{Reader, Value, Writer as Bytes};

use super::state::Work;
use super::wire::{Effect, Handed, Header, address, list, option, unknown, value, write_each};
use crate::chunk::codec::Chunk;
use crate::chunk::fold::{Content, kind_at};
use crate::chunk::key::Inc;
use crate::doc::Address;
use crate::error::Error;
use crate::fold::{Fold, Splice};

pub(super) struct Render {
    header: Header,
    mode: Mode,
    /// docs/spec/fields/conflicts.yaml, Retracted
    originals: BTreeMap<Address, BTreeMap<Inc, Chunk>>,
    /// docs/spec/fields/log.yaml, Named
    unkept: BTreeSet<Address>,
}

/// docs/spec/fields/kinds.yaml, Diff
enum Mode {
    Whole,
    Spliced(Value),
    Shown {
        opened: Value,
        whole: bool,
        raw: bool,
    },
}

impl Render {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let header = Header::read(reader)?;
        let mode = match reader.byte()? {
            0 => Mode::Whole,
            1 => Mode::Spliced(value(reader)?),
            2 => Mode::Shown {
                opened: value(reader)?,
                whole: reader.bool()?,
                raw: reader.bool()?,
            },
            _ => return Err(unknown()),
        };
        let mut originals: BTreeMap<Address, BTreeMap<Inc, Chunk>> = BTreeMap::new();
        let mut unkept = BTreeSet::new();
        for (at, inc, chunk) in list(reader, |reader| {
            let at = address(reader)?;
            let inc = reader.u32()?;
            let content = Content::of(kind_at(&header.kind, &at.spelled())?)?;
            let chunk = option(reader, |reader| Ok(content.chunk(reader.slice()?, inc)?))?;
            Ok((at, inc, chunk))
        })? {
            match chunk {
                Some(chunk) => {
                    originals.entry(at).or_default().insert(inc, chunk);
                }
                None => {
                    unkept.insert(at);
                }
            }
        }
        Ok(Self {
            header,
            mode,
            originals,
            unkept,
        })
    }

    pub(super) fn answer(self, handed: Handed<'_>, out: &mut Bytes) -> Result<(), Error> {
        let chunked = handed.chunked();
        let mut docs = handed.of(&self.header.kind);
        let mut fold = Fold::new(self.header.field(Work::default()), &mut docs);
        let (originals, unkept) = (self.originals, self.unkept);
        let step = match &self.mode {
            Mode::Whole => fold.render().map(|value| vec![value]),
            Mode::Spliced(opened) => {
                fold.spliced(Splice::Spliced(opened), (originals, unkept), chunked)
            }
            Mode::Shown { opened, whole, raw } => {
                let shown = Splice::Shown {
                    opened,
                    whole: *whole,
                    raw: *raw,
                };
                fold.spliced(shown, (originals, unkept), chunked)
            }
        };
        let counted = matches!(self.mode, Mode::Shown { .. });
        Effect::of(step.map(Effect::Moved))?.write(out, |out, values| {
            if counted {
                write_each(out, &values, |out, value| value.write(out));
            } else {
                for value in values {
                    value.write(out);
                }
            }
            Ok(())
        })
    }
}
