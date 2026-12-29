//! docs/spec/storage/outbox.md, Kept

use super::unreadable;
use crate::error::StorageError;
use value::Value;

/// docs/spec/storage/outbox.md, Kept
const ROW: u8 = 0;
const REJECTED: u8 = 2;
const JOB: u8 = 4;
const FRAME: u8 = 5;
const PUSHED: u8 = 7;
const PAIR: u8 = 9;
const FILE: u8 = 10;
const KEYRING: u8 = 11;
const CHUNK: u8 = 12;
const PASSED: u8 = 13;
/// docs/spec/storage/outbox.md, Kept
const MINTED: u8 = 0x10;
/// docs/spec/storage/outbox.md, Kept
const ROOMS: &str = "_rooms/";
/// docs/spec/storage/outbox.md, Kept
pub(crate) const PUSHES: &str = "_pushed";

/// docs/spec/storage/outbox.md, Kept
pub(crate) fn framed_key((room, author, turn): (&str, u64, u64)) -> (String, String) {
    (format!("{ROOMS}{room}"), format!("{author}:{turn}"))
}
/// docs/spec/storage/outbox.md, Kept
pub(crate) fn chunk_key(file: &str, index: u64) -> String {
    format!("{file}/{index}")
}

pub(crate) fn framed_of(table: &str, id: &str) -> Result<(String, u64, u64), StorageError> {
    let shape = || unreadable("a kept frame's key is not its room, author and turn");
    let room = table.strip_prefix(ROOMS).ok_or_else(shape)?;
    let (author, turn) = id.split_once(':').ok_or_else(shape)?;
    Ok((
        room.to_owned(),
        author.parse().map_err(|_| shape())?,
        turn.parse().map_err(|_| shape())?,
    ))
}

/// docs/spec/storage/outbox.md, Kept, Records
pub(crate) struct ItemRecord {
    out: value::Writer<'static>,
}

impl ItemRecord {
    #[must_use]
    pub(crate) fn new(identity: &str) -> Self {
        let mut out = value::Writer::new();
        out.str(identity);
        Self { out }
    }

    fn key(&mut self, kind: u8, table: &str, id: &str) {
        let minted = value::Minted::decode(id).filter(|minted| minted.table == table);
        self.out
            .byte(kind | if minted.is_some() { MINTED } else { 0 });
        self.out.str(table);
        match minted {
            Some(minted) => self.out.raw(&minted.bits),
            None => self.out.str(id),
        }
    }

    pub(crate) fn row(&mut self, table: &str, id: &str, created: f64, fields: &[u8]) {
        self.key(ROW, table, id);
        self.out.f64(created);
        self.out.bytes(fields);
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(crate) fn rejected(&mut self, id: &str, created: f64, fields: &[u8]) {
        self.key(REJECTED, "", id);
        self.out.f64(created);
        self.out.bytes(fields);
    }

    /// docs/spec/mutations/scheduler.yaml, Ended
    pub(crate) fn job(&mut self, id: &str, fields: &[u8]) {
        self.key(JOB, crate::keyspace::schedules::SCHEDULED_FUNCTIONS, id);
        self.out.bytes(fields);
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(crate) fn framed(&mut self, (table, id): (&str, &str), record: &[u8]) {
        self.key(FRAME, table, id);
        self.out.bytes(&tagged(&mut |out| out.bytes(record)));
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub(crate) fn pushed(&mut self, mutation_id: &str, frames: &[crate::room::Pushed]) {
        let mut roomed: std::collections::BTreeMap<&str, Vec<crate::room::Pushed>> =
            std::collections::BTreeMap::new();
        for frame in frames {
            roomed.entry(&frame.room).or_default().push(frame.clone());
        }
        let rooms: Vec<(&str, Vec<u8>)> = roomed
            .into_iter()
            .map(|(room, held)| (room, crate::types::Origin::PushFrames(held).encode()))
            .collect();
        self.key(PUSHED, PUSHES, mutation_id);
        self.out.bytes(&tagged(&mut |out| {
            out.count(rooms.len());
            for (room, frames) in &rooms {
                out.str(room);
                out.bytes(frames);
            }
        }));
    }

    pub(crate) fn pair(&mut self, table: &str, from: &str, to: &str) {
        self.key(PAIR, table, from);
        self.out.str(to);
    }

    pub(crate) fn keyring(&mut self, root: &[u8; 32], entries: &[Vec<u8>]) {
        self.key(KEYRING, "", &value::Hex::encode(root));
        let mut held = value::Writer::new();
        held.count(entries.len());
        for entry in entries {
            held.bytes(entry);
        }
        self.out.bytes(&held.finish());
    }

    pub(crate) fn file(&mut self, file: &Filed<'_>) {
        self.key(FILE, "", file.id);
        for text in [file.content_type, file.url] {
            self.out.bool(text.is_some());
            if let Some(text) = text {
                self.out.str(text);
            }
        }
        self.out.i64(file.created);
        self.out.u64(file.size);
        self.out.raw(&file.digest);
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn chunk(&mut self, file: &str, index: u64, bytes: &[u8]) {
        self.key(CHUNK, "", file);
        self.out.u64(index);
        self.out.bytes(bytes);
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn passed(&mut self, from: [u8; 16], at: u64) {
        self.key(PASSED, "", &format!("{}/{at}", value::Hex::encode(&from)));
    }

    #[must_use]
    pub(crate) fn finish(self) -> Vec<u8> {
        self.out.finish()
    }
}

/// docs/spec/storage/outbox.md, Kept
fn keyring(root: &str, held: &[u8]) -> Result<Vec<crate::types::SealEntry>, StorageError> {
    let shape = || unreadable("a kept keyring item is not its root and calls");
    let root = value::Hex::array::<32>(root).ok_or_else(shape)?;
    if held.is_empty() {
        return Ok(Vec::new());
    }
    let mut input = value::Reader::new(held);
    let count = input.count().map_err(|_| shape())?;
    let mut entries = Vec::new();
    for _ in 0..count {
        let bytes = input.bytes().map_err(|_| shape())?;
        entries.push(crate::types::SealEntry { root, bytes });
    }
    Ok(entries)
}

/// docs/spec/storage/outbox.md, Kept, Restored
pub(crate) fn kept_record(value: &[u8]) -> Result<Option<&[u8]>, StorageError> {
    let shape = |_| unreadable("a kept frame's value is not its contract and record");
    let mut input = value::Reader::new(value);
    if input.str().map_err(shape)? != crate::CURRENT_STORAGE_BINDING_CONTRACT_ID {
        return Ok(None);
    }
    input.slice().map(Some).map_err(shape)
}

/// docs/spec/storage/outbox.md, Kept, Restored
pub(crate) fn kept_rooms(value: &[u8]) -> Result<Vec<(String, Vec<u8>)>, StorageError> {
    let shape = |_| unreadable("a kept push is not its contract and rooms");
    let mut input = value::Reader::new(value);
    if input.str().map_err(shape)? != crate::CURRENT_STORAGE_BINDING_CONTRACT_ID {
        return Ok(Vec::new());
    }
    let count = input.count().map_err(shape)?;
    let mut rooms = Vec::new();
    for _ in 0..count {
        rooms.push((
            input.str().map_err(shape)?,
            input.slice().map_err(shape)?.to_vec(),
        ));
    }
    Ok(rooms)
}

/// docs/spec/storage/outbox.md, Kept
fn tagged(value: &mut dyn FnMut(&mut value::Writer<'_>)) -> Vec<u8> {
    let mut out = value::Writer::new();
    out.str(crate::CURRENT_STORAGE_BINDING_CONTRACT_ID);
    value(&mut out);
    out.finish()
}

/// docs/spec/storage/outbox.md, Kept
struct Item<'a> {
    identity: String,
    table: String,
    id: String,
    kind: u8,
    created: f64,
    fields: &'a [u8],
}

impl<'a> Item<'a> {
    /// docs/spec/storage/outbox.md, Kept
    fn read(payload: &'a [u8]) -> Result<Self, StorageError> {
        let shape = |_| unreadable("an item is not its partition, key and value");
        let mut input = value::Reader::new(payload);
        let identity = input.str().map_err(shape)?;
        let flags = input.byte().map_err(shape)?;
        let table = input.str().map_err(shape)?;
        let id = if flags & MINTED == 0 {
            input.str().map_err(shape)?
        } else {
            let bits = input.array::<16>().map_err(shape)?;
            value::Minted {
                table: &table,
                bits,
            }
            .text()
        };
        let kind = flags & !MINTED;
        let (created, fields) = match kind {
            ROW | REJECTED => (input.f64().map_err(shape)?, input.slice().map_err(shape)?),
            JOB | FRAME | PUSHED | KEYRING => (0.0, input.slice().map_err(shape)?),
            FILE | CHUNK => (0.0, input.rest()),
            PAIR => (0.0, input.text().map_err(shape)?.as_bytes()),
            PASSED => (0.0, &[][..]),
            _ => return Err(unreadable("an item of a kind this version does not hold")),
        };
        Ok(Self {
            identity,
            table,
            id,
            kind,
            created,
            fields,
        })
    }
}

pub enum KeptItem {
    /// docs/spec/storage/outbox.md, Keep
    Passed,
    File {
        id: String,
        content_type: Option<String>,
        url: Option<String>,
        created: i64,
        size: u64,
        digest: [u8; 32],
    },
    /// docs/spec/storage/outbox.md, Kept
    Chunk { bytes: Vec<u8> },
    Row {
        table: String,
        id: String,
        value: Value,
    },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/storage/ids.md, Reset
    Pair {
        table: String,
        from: String,
        to: String,
    },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/revisions.yaml, Kept
    Rejected { id: String, value: Value },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    Job { id: String, value: Value },
    /// docs/spec/sync/peers.yaml, Forked
    Framed {
        table: String,
        id: String,
        record: Vec<u8>,
    },
    /// docs/spec/sync/peers.yaml, Headed
    Pushed { id: String, rooms: Vec<u8> },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/keys.yaml, Borne
    Keyring {
        entries: Vec<crate::types::SealEntry>,
    },
}

impl KeptItem {
    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn key(payload: &[u8]) -> Result<(String, String, String), StorageError> {
        let Item {
            identity,
            table,
            id,
            kind,
            fields,
            ..
        } = Item::read(payload)?;
        let id = if kind == CHUNK {
            let index = value::Reader::new(fields)
                .u64()
                .map_err(|_| unreadable("a kept chunk has no place"))?;
            chunk_key(&id, index)
        } else {
            id
        };
        Ok((identity, table, id))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn decode(payload: &[u8]) -> Result<Self, StorageError> {
        let Item {
            table,
            id,
            kind,
            created,
            fields,
            ..
        } = Item::read(payload)?;
        let value = |created: Option<f64>| {
            let Ok(Value::Object(mut object)) = Value::decode(fields) else {
                return Err(unreadable("a kept item's value is not an object"));
            };
            if let Some(created) = created {
                object.insert("_creationTime".to_owned(), Value::Float64(created));
            }
            Ok(Value::Object(object))
        };
        Ok(match kind {
            ROW => Self::Row {
                value: value(Some(created))?,
                table,
                id,
            },
            REJECTED => Self::Rejected {
                value: value(Some(created))?,
                id,
            },
            JOB => Self::Job {
                value: value(None)?,
                id,
            },
            FRAME => {
                framed_of(&table, &id)?;
                Self::Framed {
                    record: fields.to_vec(),
                    table,
                    id,
                }
            }
            PUSHED => Self::Pushed {
                rooms: fields.to_vec(),
                id,
            },
            PAIR => Self::Pair {
                table,
                from: id,
                to: String::from_utf8_lossy(fields).into_owned(),
            },
            PASSED => Self::Passed,
            KEYRING => Self::Keyring {
                entries: keyring(&id, fields)?,
            },
            CHUNK => {
                let mut input = value::Reader::new(fields);
                let mut read = || -> Result<_, value::Refusal> {
                    input.u64()?;
                    input.bytes()
                };
                Self::Chunk {
                    bytes: read().map_err(|_| unreadable("a kept chunk does not read"))?,
                }
            }
            _ => {
                let mut input = value::Reader::new(fields);
                let read = || -> Result<_, value::Refusal> {
                    let text = |input: &mut value::Reader<'_>| {
                        input.bool()?.then(|| input.str()).transpose()
                    };
                    let item = Self::File {
                        content_type: text(&mut input)?,
                        url: text(&mut input)?,
                        created: input.i64()?,
                        size: input.u64()?,
                        digest: input.array::<32>()?,
                        id,
                    };
                    input.finish()?;
                    Ok(item)
                };
                read().map_err(|_| unreadable("a kept file's meta does not read"))?
            }
        })
    }
}

pub(crate) struct Filed<'a> {
    pub(crate) id: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) url: Option<&'a str>,
    pub(crate) created: i64,
    pub(crate) size: u64,
    pub(crate) digest: [u8; 32],
}
