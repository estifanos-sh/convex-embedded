//! docs/engineering/shape.yaml, Engines

use std::cell::RefCell;

use value::{Reader, Value, Writer as Bytes};

use crate::chunk::fold::correct::correct;
use crate::chunk::fold::stored;
use crate::fold::{Fold, Frontier, Row};
use crate::id::{WRITER, Writer};
use crate::{Error, Kind};

const OPEN: u8 = 0;
const APPLY: u8 = 1;
const SPEND: u8 = 2;
const FRONTIER: u8 = 3;
const VALUE: u8 = 4;
const ENCODE: u8 = 5;
const WRITE: u8 = 6;
const SETTLE: u8 = 7;
const CORRECT: u8 = 8;
const CHUNKS: u8 = 9;

const ANSWERED: u8 = 0;
const INVARIANT: u8 = 1;
const LIMITED: u8 = 2;
const INVALID: u8 = 3;

#[derive(Default)]
struct Instance {
    buffer: Vec<u8>,
    fold: Option<Fold>,
}

thread_local! {
    static INSTANCE: RefCell<Instance> = RefCell::new(Instance::default());
}

#[unsafe(no_mangle)]
pub extern "C" fn room(len: usize) -> *mut u8 {
    INSTANCE.with_borrow_mut(|instance| {
        instance.buffer.clear();
        instance.buffer.resize(len, 0);
        instance.buffer.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn call() -> *const u8 {
    INSTANCE.with_borrow_mut(|instance| {
        let input = std::mem::take(&mut instance.buffer);
        let mut answer = match answered(&mut instance.fold, &input) {
            Ok(answer) => answer,
            Err(error) => failed(&error, input.first() == Some(&CORRECT)),
        };
        let length = u32::try_from(answer.len()).unwrap_or(u32::MAX);
        answer.splice(0..0, length.to_le_bytes());
        instance.buffer = answer;
        instance.buffer.as_ptr()
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: &Error, corrected: bool) -> Vec<u8> {
    let mut out = Bytes::new();
    out.byte(match error {
        Error::Limit(_) => LIMITED,
        Error::Invalid(_) if corrected => INVALID,
        _ => INVARIANT,
    });
    out.str(&error.to_string());
    out.finish()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unknown() -> Error {
    Error::invalid("a call the engine does not answer")
}

fn answered(held: &mut Option<Fold>, input: &[u8]) -> Result<Vec<u8>, Error> {
    let mut reader = Reader::new(input);
    let verb = reader.byte()?;
    let mut out = Bytes::new();
    out.byte(ANSWERED);
    if verb == OPEN {
        let kind = kind(&mut reader)?;
        let level = usize::try_from(reader.u32()?).map_err(|_| unknown())?;
        *held = Some(if reader.bool()? {
            Fold::decode(kind, level, reader.slice()?)?
        } else {
            Fold::new(kind, level)
        });
        return Ok(out.finish());
    }
    if verb == CORRECT {
        correct(&kind(&mut reader)?, &mut reader, &mut out)?;
        return Ok(out.finish());
    }
    if verb == CHUNKS {
        stored::write(kind, &mut reader, &mut out)?;
        return Ok(out.finish());
    }
    let fold = held.as_mut().ok_or_else(unknown)?;
    match verb {
        APPLY => fold.apply(&Row::decode(reader.rest())?)?,
        SPEND => {
            let (writer, counter) = dot(&mut reader)?;
            fold.spend(&writer, counter)?;
        }
        FRONTIER => {
            let frontier = fold.frontier();
            out.count(frontier.entries().len());
            for (writer, counter) in frontier.entries() {
                out.raw(&writer.0);
                out.u64(*counter);
            }
        }
        VALUE => {
            let frontier = seen(&mut reader)?;
            fold.value(frontier.as_ref())?.write(&mut out);
        }
        ENCODE => out.raw(&fold.encode()?),
        WRITE => {
            let frontier = seen(&mut reader)?;
            let (writer, counter) = dot(&mut reader)?;
            let (minter, clock) = dot(&mut reader)?;
            let written = Value::read(&mut reader)?;
            let ops = fold.write(
                frontier.as_ref(),
                (&writer, counter),
                (&minter, clock),
                &written,
            )?;
            let row = Row {
                writer,
                counter,
                stamp: 0,
                frontier: Frontier::default(),
                ops,
            };
            out.raw(&row.encode());
        }
        SETTLE => {
            let (writer, counter) = dot(&mut reader)?;
            fold.settle(&writer, counter, reader.u64()?)?;
        }
        _ => return Err(unknown()),
    }
    Ok(out.finish())
}

fn dot(reader: &mut Reader<'_>) -> Result<(Writer, u64), Error> {
    Ok((Writer(reader.array::<WRITER>()?), reader.u64()?))
}

fn seen(reader: &mut Reader<'_>) -> Result<Option<Frontier>, Error> {
    if !reader.bool()? {
        return Ok(None);
    }
    let count = reader.count()?;
    let mut known = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        known.push(dot(reader)?);
    }
    Ok(Some(Frontier::new(known)))
}

fn kind(reader: &mut Reader<'_>) -> Result<Kind, Error> {
    Ok(match reader.byte()? {
        0 => Kind::Value,
        1 => Kind::Text,
        2 => Kind::Rich,
        3 => Kind::List(Box::new(kind(reader)?)),
        4 => Kind::Tree(Box::new(kind(reader)?)),
        5 => {
            let count = reader.count()?;
            let mut fields = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let name = reader.str()?;
                fields.push((name, kind(reader)?));
            }
            Kind::Map(fields)
        }
        6 => Kind::Set,
        7 => Kind::Count,
        8 => Kind::Cell,
        _ => return Err(unknown()),
    })
}
