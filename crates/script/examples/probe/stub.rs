//! A stub of the core behind the port, the same whichever engine shape runs a handler: rows in a
//! map by id as their value encoding, each table's ids in insertion order, and the operations
//! `probes/db.js` names. What it spends is timed (and, in a counted build, its allocations
//! counted) apart from the engine's.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use script::{Answer, Effect, Outcome, Port, RunId};
use value::{Object, Tag, Value, Writer};

const GET: u32 = 0;
const TAKE: u32 = 1;
const PATCH: u32 = 0;
const INSERT: u32 = 1;

#[derive(Debug)]
pub(crate) enum Settled {
    Returned(Vec<u8>),
    Threw(String),
}

#[derive(Default)]
pub(crate) struct Stub {
    rows: HashMap<String, Vec<u8>>,
    tables: HashMap<String, Vec<String>>,
    next: u64,
    answer: Vec<u8>,
    pub(crate) settled: Option<Settled>,
    pub(crate) spent: Duration,
    pub(crate) allocated: u64,
    pub(crate) reads: u64,
    pub(crate) writes: u64,
}

#[cfg(feature = "heap")]
fn blocks() -> u64 {
    crate::HEAP.thread().blocks
}

#[cfg(not(feature = "heap"))]
fn blocks() -> u64 {
    0
}

impl Stub {
    fn charge<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let (at, before) = (Instant::now(), blocks());
        let out = work(self);
        self.allocated += blocks() - before;
        self.spent += at.elapsed();
        out
    }

    pub(crate) fn insert(&mut self, table: &str, value: Value) -> String {
        self.next += 1;
        let id = format!("{table}|{:032x}", self.next);
        let mut row = match value {
            Value::Object(fields) => fields,
            _ => Object::new(),
        };
        row.insert("_id", Value::String(id.clone()));
        row.insert(
            "_creationTime",
            Value::Float64(1_792_000_000_000.0 + self.next as f64),
        );
        self.rows.insert(id.clone(), Value::Object(row).encode());
        self.tables
            .entry(table.to_owned())
            .or_default()
            .push(id.clone());
        id
    }

    pub(crate) fn row(&self, id: &str) -> Option<Value> {
        self.rows
            .get(id)
            .and_then(|bytes| Value::decode(bytes).ok())
    }

    pub(crate) fn take(&mut self) -> Result<Vec<u8>, String> {
        match self.settled.take() {
            Some(Settled::Returned(bytes)) => Ok(bytes),
            Some(Settled::Threw(message)) => Err(message),
            None => Err("the run did not settle".to_owned()),
        }
    }

    fn read_op(&mut self, op: u32, args: &[u8]) -> Result<(), String> {
        self.reads += 1;
        let args = Value::decode(args).map_err(|refusal| refusal.to_string())?;
        self.answer.clear();
        match (op, args) {
            (GET, Value::String(id)) => match self.rows.get(&id) {
                Some(row) => self.answer.extend_from_slice(row),
                None => self.answer.push(Tag::NULL),
            },
            (TAKE, Value::Array(args)) => {
                let (Some(Value::String(table)), Some(Value::Float64(limit))) =
                    (args.first(), args.get(1))
                else {
                    return Err("take([table, limit])".to_owned());
                };
                let ids = self.tables.get(table).map_or(&[][..], Vec::as_slice);
                let count = ids.len().min(*limit as usize);
                self.answer.push(Tag::ARRAY);
                Writer::varint(&mut self.answer, count as u64);
                for id in &ids[..count] {
                    self.answer.extend_from_slice(&self.rows[id]);
                }
            }
            _ => return Err(format!("no read {op}")),
        }
        Ok(())
    }

    fn write_op(&mut self, op: u32, args: &[u8]) -> Result<(), String> {
        self.writes += 1;
        let Value::Array(mut args) = Value::decode(args).map_err(|refusal| refusal.to_string())?
        else {
            return Err("a write takes [target, value]".to_owned());
        };
        let value = args.pop().unwrap_or(Value::Null);
        let Some(Value::String(target)) = args.pop() else {
            return Err("a write names its target".to_owned());
        };
        self.answer.clear();
        match op {
            INSERT => {
                let id = self.insert(&target, value);
                self.answer = Value::String(id).encode();
            }
            PATCH => {
                let Some(Value::Object(mut row)) = self.row(&target) else {
                    return Err(format!("no document {target}"));
                };
                if let Value::Object(fields) = value {
                    for (name, value) in fields {
                        row.insert(name, value);
                    }
                }
                self.rows.insert(target, Value::Object(row).encode());
                self.answer.push(Tag::NULL);
            }
            _ => return Err(format!("no write {op}")),
        }
        Ok(())
    }
}

impl Port for Stub {
    fn read(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        match self.charge(|stub| stub.read_op(op, args)) {
            Ok(()) => Ok(&self.answer),
            Err(message) => {
                self.answer = message.into_bytes();
                Err(std::str::from_utf8(&self.answer).unwrap_or_default())
            }
        }
    }

    fn write(&mut self, op: u32, args: &[u8]) -> Answer<'_> {
        match self.charge(|stub| stub.write_op(op, args)) {
            Ok(()) => Ok(&self.answer),
            Err(message) => {
                self.answer = message.into_bytes();
                Err(std::str::from_utf8(&self.answer).unwrap_or_default())
            }
        }
    }

    fn effect(&mut self, _op: u32, _args: &[u8], _effect: Effect) -> Result<(), &str> {
        Err("the stub core performs no effect")
    }

    fn finish(&mut self, _run: RunId, outcome: Outcome<'_>) {
        self.charge(|stub| {
            stub.settled = Some(match outcome {
                Outcome::Returned(bytes) => Settled::Returned(bytes.to_vec()),
                Outcome::Threw(thrown) => {
                    Settled::Threw(format!("threw {}: {}", thrown.name, thrown.message))
                }
            });
        });
    }
}
