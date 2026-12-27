//! docs/spec/fields/log.yaml, Keeps, Paged, Bounded, Valued

use std::collections::{BTreeMap, BTreeSet};

use value::{Reader, Value, Writer as Bytes};

use super::state::{Carried, Part, Settled, Stand, Work};
use super::wire::{
    Effect, Handed, Header, Tag, address, bound, edits, list, option, unknown, value,
    write_address, write_each, write_edits, write_held,
};
use crate::chunk::fold::kept::Residue;
use crate::chunk::key::Tie;
use crate::chunk::rank::Rank;
use crate::doc::{Address, DocId};
use crate::error::Error;
use crate::fold::{
    self as engine, Bound, Edited, Field, Finish, Fold, Judged, Refused, Splice, Stop,
};

/// docs/spec/fields/log.yaml, Keeps
pub(super) struct Write {
    header: Header,
    /// docs/spec/fields/log.yaml, Bounded
    bytes: i64,
    bound: Bound,
    finish: Option<Finish>,
    opened: Option<Value>,
    work: Work,
    records: Vec<Record>,
    /// docs/spec/sync/peers.yaml, Indexed
    ties: Vec<(u32, Option<Tie>)>,
}

/// docs/spec/fields/log.yaml, Bounded
struct Record {
    own: u32,
    tie: Tie,
    rank: Option<Rank>,
    judged: Judged,
    rows: Vec<Edited>,
}

/// docs/spec/fields/log.yaml, Keeps
struct Ran {
    refused: Option<Refused>,
    bytes: i64,
    whole: bool,
    floored: bool,
    landed: bool,
    rows: Vec<Edited>,
    tie: Tie,
}

/// docs/spec/fields/log.yaml, Keeps, Paged
struct Written {
    ran: Vec<Ran>,
    settled: Settled,
    rendered: Option<Value>,
}

impl Record {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let own = reader.u32()?;
        let tie = reader.u64()?;
        let rank = option(reader, |reader| Ok(Rank::read(reader)?))?;
        let judge = reader.byte()?;
        let limit = option(reader, |reader| Ok(reader.i64()?))?;
        let judged = match judge {
            0 => Judged::None,
            1 => Judged::Bytes { limit },
            2 => Judged::Held { limit },
            3 => Judged::Admit { tie, limit },
            4 => Judged::Adopt { tie },
            5 => Judged::Seeded { tie },
            _ => return Err(unknown()),
        };
        Ok(Self {
            own,
            tie,
            rank,
            judged,
            rows: joined(edits(reader, tie)?),
        })
    }
}

/// docs/spec/sync/peers.yaml, Folded
fn joined(rows: Vec<Edited>) -> Vec<Edited> {
    let mut at = BTreeMap::new();
    let mut out: Vec<Edited> = Vec::with_capacity(rows.len());
    for edited in rows {
        let place = *at.entry(edited.address.clone()).or_insert(out.len());
        match out.get_mut(place) {
            Some(held) => held.ops.extend(edited.ops),
            None => out.push(edited),
        }
    }
    out
}

/// docs/spec/fields/log.yaml, Parted
fn body(tag: Tag) -> Result<DocId, Error> {
    Ok(match tag {
        Tag::Chunk(inc) => DocId::Chunk(inc),
        Tag::Ids(number) => DocId::Ids(number),
        Tag::Slots(number) => DocId::Slots(number),
        Tag::Values(number) => DocId::Values(number),
        Tag::Router | Tag::Shelves | Tag::Map(_) | Tag::Born | Tag::Under | Tag::Head => {
            return Err(unknown());
        }
    })
}

fn addresses(reader: &mut Reader<'_>) -> Result<BTreeSet<Address>, Error> {
    Ok(list(reader, address)?.into_iter().collect())
}

impl Part {
    fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(Self {
            address: address(reader)?,
            stand: match reader.byte()? {
                0 => Stand::Stored,
                1 => Stand::Unwritten,
                2 => Stand::Laid,
                _ => return Err(unknown()),
            },
            residue: Residue::read(reader)?,
            fresh: list(reader, |reader| body(Tag::read(reader)?))?
                .into_iter()
                .collect(),
        })
    }

    fn write(&self, out: &mut Bytes) {
        write_address(out, &self.address);
        out.byte(match self.stand {
            Stand::Stored => 0,
            Stand::Unwritten => 1,
            Stand::Laid => 2,
        });
        self.residue.write(out);
        out.count(self.fresh.len());
        for &id in &self.fresh {
            Tag::from(id).write(out);
        }
    }
}

impl Work {
    /// docs/engineering/shape.yaml, Engines
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let held = option(reader, |reader| Ok(reader.slice()?))?;
        held.map_or_else(
            || Ok(Self::default()),
            |held| {
                let reader = &mut Reader::new(held);
                Ok(Self {
                    parts: list(reader, Part::read)?,
                    carried: Carried {
                        reached: addresses(reader)?,
                        fallen: addresses(reader)?,
                        puts: addresses(reader)?,
                    },
                })
            },
        )
    }

    fn write(&self, out: &mut Bytes) {
        let mut work = Bytes::new();
        write_each(&mut work, &self.parts, |out, part| part.write(out));
        let Carried {
            reached,
            fallen,
            puts,
        } = &self.carried;
        for addresses in [reached, fallen, puts] {
            work.count(addresses.len());
            for at in addresses {
                write_address(&mut work, at);
            }
        }
        out.bytes(&work.finish());
    }
}

fn write_refused(out: &mut Bytes, refused: Option<&Refused>) {
    match refused {
        None => out.byte(0),
        Some(Refused::Held) => out.byte(1),
        Some(Refused::Over) => out.byte(2),
        Some(Refused::Untied {
            index,
            spelled,
            held,
        }) => {
            out.byte(3);
            out.u32(*index);
            out.u64(*spelled);
            out.u64(*held);
        }
        Some(Refused::Crowded) => out.byte(4),
        Some(Refused::Unnamed) => out.byte(5),
        Some(Refused::Collided) => out.byte(6),
        Some(Refused::Foreign(said)) => {
            out.byte(7);
            out.str(said);
        }
    }
}

fn write_refs(out: &mut Bytes, docs: &[(Address, DocId)]) {
    write_each(out, docs, |out, (at, id)| {
        write_address(out, at);
        Tag::from(*id).write(out);
    });
}

impl Written {
    fn write(out: &mut Bytes, written: Self) -> Result<(), Error> {
        let Self {
            ran,
            settled,
            rendered,
        } = written;
        out.count(ran.len());
        for each in ran {
            write_refused(out, each.refused.as_ref());
            out.i64(each.bytes);
            out.bool(each.whole);
            out.bool(each.floored);
            out.bool(each.landed);
            write_edits(out, each.rows, each.tie)?;
        }
        out.u32(settled.next);
        write_held(out, &settled.held)?;
        write_refs(out, &settled.put);
        write_refs(out, &settled.out);
        write_each(out, &settled.listed, |out, (at, listed)| {
            write_address(out, at);
            out.bool(*listed);
        });
        write_each(out, &settled.gone, |out, (at, docs)| {
            write_address(out, at);
            write_each(out, docs, |out, id| Tag::from(*id).write(out));
        });
        out.bool(settled.first.is_some());
        if let Some(first) = settled.first {
            out.u32(first);
        }
        write_each(out, &settled.entries, |out, (inc, chars)| {
            out.u32(*inc);
            out.u32(*chars);
        });
        out.bool(rendered.is_some());
        if let Some(value) = rendered {
            value.write(out);
        }
        settled.work.write(out);
        Ok(())
    }
}

/// docs/spec/fields/log.yaml, Keeps, Paged, Bounded
fn run(
    mut fold: Fold<'_>,
    records: Vec<Record>,
    finish: Option<Finish>,
    opened: Option<&Value>,
    handed: BTreeSet<Address>,
) -> Result<Effect<Written>, Stop> {
    let mut ran = Vec::with_capacity(records.len());
    let mut records = records.into_iter();
    let (mut fold, finish) = loop {
        let Some(record) = records.next() else {
            break (fold, finish);
        };
        let (next, applied) = fold.apply(record.own, record.rank, &record.rows, record.judged)?;
        let (next, refused) = match next {
            engine::Ran::Open(next) => (next, None),
            engine::Ran::Refused(next, refused) => (next, Some(refused)),
            engine::Ran::Unread(indexes) => return Ok(Effect::Unread(indexes)),
        };
        let ended = refused.is_some();
        ran.push(Ran {
            refused,
            bytes: applied.bytes,
            whole: applied.whole,
            floored: applied.floored,
            landed: applied.rows == record.rows,
            rows: applied.rows,
            tie: record.tie,
        });
        if ended {
            break (next, None);
        }
        fold = next;
    };
    let rendered = match opened {
        Some(opened) => fold
            .spliced(Splice::Spliced(opened), Default::default(), handed)?
            .pop(),
        None => None,
    };
    Ok(Effect::Moved(Written {
        ran,
        settled: fold.settle(finish)?,
        rendered,
    }))
}

impl Write {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        Ok(Self {
            header: Header::read(reader)?,
            bytes: reader.i64()?,
            bound: bound(reader)?,
            finish: option(reader, |reader| {
                Ok(Finish {
                    version: reader.u32()?,
                    next: reader.u32()?,
                })
            })?,
            opened: option(reader, value)?,
            work: Work::read(reader)?,
            records: list(reader, Record::read)?,
            ties: list(reader, |reader| {
                Ok((reader.u32()?, option(reader, |reader| Ok(reader.u64()?))?))
            })?,
        })
    }

    pub(super) fn answer(self, handed: Handed<'_>, out: &mut Bytes) -> Result<(), Error> {
        let chunked = handed.chunked();
        let headed = handed.headed();
        let mut docs = handed.of(&self.header.kind);
        let field = Field {
            bound: self.bound,
            bytes: self.bytes,
            ties: &self.ties,
            ..self.header.field(self.work)
        };
        let fold = Fold::new(field, &mut docs);
        let step = run(
            fold,
            self.records,
            self.finish,
            self.opened.as_ref(),
            chunked,
        );
        Effect::of(step)?.write(out, |out, written| {
            out.bool(headed.is_some());
            if let Some(headed) = headed {
                out.u32(headed);
            }
            Written::write(out, written)
        })
    }
}
