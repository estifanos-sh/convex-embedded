//! docs/spec/storage/outbox.md, Items

use super::record::Row;
use super::record::unpacked;
use super::rename::rename;
use super::unreadable;
use crate::error::StorageError;
use rustc_hash::FxHashMap;
use value::Object;
use value::Value;

/// docs/spec/storage/outbox.md, Items
const ROW: u8 = 0;
const GONE: u8 = 1;
const REJECTED: u8 = 2;
const RETRACTED: u8 = 3;
const JOB: u8 = 4;
const FRAME: u8 = 5;
const UNFRAMED: u8 = 6;
const PUSHED: u8 = 7;
const UNPUSHED: u8 = 8;
const PAIR: u8 = 9;
const FILE: u8 = 10;
const KEYRING: u8 = 11;
/// docs/spec/storage/outbox.md, Items
const MINTED: u8 = 0x10;
/// docs/spec/storage/outbox.md, Items
const ROOMS: &str = "_rooms/";
/// docs/spec/storage/outbox.md, Items
pub(crate) const PUSHES: &str = "_pushed";

fn framed_table(room: &str) -> String {
    format!("{ROOMS}{room}")
}

fn framed_id(author: u64, turn: u64) -> String {
    format!("{author}:{turn}")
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
    pub(super) out: value::Writer<'static>,
}

impl ItemRecord {
    #[must_use]
    pub(crate) fn new(identity: &str) -> Self {
        let mut out = value::Writer::new();
        out.str(identity);
        Self { out }
    }

    pub(super) fn key(&mut self, kind: u8, table: &str, id: &str) {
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

    pub(crate) fn gone(&mut self, table: &str, id: &str) {
        self.key(GONE, table, id);
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub(crate) fn rejected(&mut self, id: &str, created: f64, fields: &[u8]) {
        self.key(REJECTED, "", id);
        self.out.f64(created);
        self.out.bytes(fields);
    }

    pub(crate) fn retracted(&mut self, id: &str) {
        self.key(RETRACTED, "", id);
    }

    /// docs/spec/mutations/scheduler.yaml, Ended
    pub(crate) fn job(&mut self, id: &str, fields: &[u8]) {
        self.key(JOB, crate::keyspace::schedules::SCHEDULED_FUNCTIONS, id);
        self.out.bytes(fields);
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(crate) fn framed(&mut self, (room, author, turn): (&str, u64, u64), record: &[u8]) {
        self.key(FRAME, &framed_table(room), &framed_id(author, turn));
        self.out.bytes(&tagged(&mut |out| out.bytes(record)));
    }

    pub(crate) fn unframed(&mut self, (room, author, turn): (&str, u64, u64)) {
        self.key(UNFRAMED, &framed_table(room), &framed_id(author, turn));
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

    pub(crate) fn unpushed(&mut self, mutation_id: &str) {
        self.key(UNPUSHED, PUSHES, mutation_id);
    }

    pub(super) fn pair(&mut self, table: &str, from: &str, to: &str) {
        self.key(PAIR, table, from);
        self.out.str(to);
    }

    pub(super) fn keyring(&mut self, root: &[u8; 32], entries: &[Vec<u8>]) {
        self.key(KEYRING, "", &value::Hex::encode(root));
        let mut held = value::Writer::new();
        held.count(entries.len());
        for entry in entries {
            held.bytes(entry);
        }
        self.out.bytes(&held.finish());
    }

    pub(super) fn file(&mut self, file: &Filed<'_>) {
        self.key(FILE, "", file.id);
        for text in [file.content_type, file.url] {
            self.out.bool(text.is_some());
            if let Some(text) = text {
                self.out.str(text);
            }
        }
        self.out.i64(file.created);
        self.out.u64(file.size);
    }

    #[must_use]
    pub(crate) fn finish(self) -> Vec<u8> {
        self.out.finish()
    }
}

/// docs/spec/storage/outbox.md, Items
pub(super) fn created(mut fields: Object) -> (f64, Vec<u8>) {
    let created = match fields.remove("_creationTime") {
        Some(Value::Float64(created)) => created,
        _ => 0.0,
    };
    (created, Value::Object(fields).encode())
}

/// docs/spec/storage/outbox.md, Renames
pub(super) fn rebound(
    keep: Keep,
    payload: &[u8],
    identity: &str,
    bound: &FxHashMap<String, String>,
) -> Option<Vec<u8>> {
    let mut item = ItemRecord::new(identity);
    match keep {
        Keep::Row {
            table,
            id,
            mut value,
        } => {
            rename(&mut value, bound);
            let Value::Object(fields) = value else {
                return None;
            };
            let (at, fields) = created(fields);
            item.row(&table, &id, at, &fields);
        }
        Keep::Rejected { id, mut value } => {
            rename(&mut value, bound);
            let Value::Object(fields) = value else {
                return None;
            };
            let (at, fields) = created(fields);
            item.rejected(&id, at, &fields);
        }
        Keep::Job { id, mut value } => {
            rename(&mut value, bound);
            item.job(&id, &value.encode());
        }
        _ => return Some(payload.to_vec()),
    }
    Some(item.finish())
}

/// docs/spec/storage/outbox.md, Items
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

/// docs/spec/storage/outbox.md, Items, Restored
pub(crate) fn kept_record(value: &[u8]) -> Result<Option<&[u8]>, StorageError> {
    let shape = |_| unreadable("a kept frame's value is not its contract and record");
    let mut input = value::Reader::new(value);
    if input.str().map_err(shape)? != crate::CURRENT_STORAGE_BINDING_CONTRACT_ID {
        return Ok(None);
    }
    input.slice().map(Some).map_err(shape)
}

/// docs/spec/storage/outbox.md, Items, Restored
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

/// docs/spec/storage/outbox.md, Items
fn tagged(value: &mut dyn FnMut(&mut value::Writer<'_>)) -> Vec<u8> {
    let mut out = value::Writer::new();
    out.str(crate::CURRENT_STORAGE_BINDING_CONTRACT_ID);
    value(&mut out);
    out.finish()
}

/// docs/spec/storage/outbox.md, Kept, Records
pub(super) struct Item<'a> {
    table: String,
    id: String,
    kind: u8,
    created: f64,
    fields: &'a [u8],
    pub(super) raw: &'a [u8],
}

impl<'a> Item<'a> {
    /// docs/spec/storage/outbox.md, Records
    pub(super) fn read(unpacked: &'a [u8]) -> Result<(String, Vec<Self>), StorageError> {
        let shape = |_| unreadable("an item record is not its partition and its items");
        let mut input = value::Reader::new(unpacked);
        let identity = input.str().map_err(shape)?;
        let mut items = Vec::new();
        while !input.rest().is_empty() {
            let start = input.at();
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
                GONE | RETRACTED | UNFRAMED | UNPUSHED => (0.0, &[][..]),
                JOB | FRAME | PUSHED | KEYRING => (0.0, input.slice().map_err(shape)?),
                PAIR => (0.0, input.text().map_err(shape)?.as_bytes()),
                FILE => {
                    let meta = input.at();
                    let mut read = || -> Result<(), value::Refusal> {
                        for _ in 0..2 {
                            if input.bool()? {
                                input.text()?;
                            }
                        }
                        input.i64()?;
                        input.u64().map(drop)
                    };
                    read().map_err(shape)?;
                    (0.0, input.since(meta))
                }
                _ => return Err(unreadable("an item of a kind this version does not hold")),
            };
            items.push(Self {
                table,
                id,
                kind,
                created,
                fields,
                raw: input.since(start),
            });
        }
        Ok((identity, items))
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(super) fn keys(body: &[u8]) -> Result<Vec<Row>, StorageError> {
        let unpacked = unpacked(body)?;
        let (identity, items) = Item::read(&unpacked)?;
        Ok(items.iter().map(|item| item.key(&identity)).collect())
    }

    pub(super) fn key(&self, identity: &str) -> Row {
        (identity.to_owned(), self.table.clone(), self.id.clone())
    }

    /// docs/spec/storage/outbox.md, Items
    fn alone(payload: &'a [u8], identity: &str) -> Result<Self, StorageError> {
        let (of, mut items) = Self::read(payload)?;
        if of != identity {
            return Err(unreadable("an item of another partition"));
        }
        match (items.pop(), items.is_empty()) {
            (Some(item), true) => Ok(item),
            _ => Err(unreadable("a kept frame is not one item")),
        }
    }
}

pub enum Keep {
    Row {
        table: String,
        id: String,
        value: Value,
    },
    File {
        id: String,
        content_type: Option<String>,
        url: Option<String>,
        created: i64,
        size: u64,
    },
    /// docs/spec/storage/outbox.md, Items; docs/spec/storage/ids.md, Reset
    Pair {
        table: String,
        from: String,
        to: String,
    },
    /// docs/spec/storage/outbox.md, Kept
    Gone { table: String, id: String },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/revisions.yaml, Kept
    Rejected { id: String, value: Value },
    /// docs/spec/storage/outbox.md, Kept
    Retracted { id: String },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/mutations/scheduler.yaml, Ended
    Job { id: String, value: Value },
    /// docs/spec/sync/peers.yaml, Forked
    Framed {
        table: String,
        id: String,
        record: Option<Vec<u8>>,
    },
    /// docs/spec/sync/peers.yaml, Headed
    Pushed { id: String, rooms: Option<Vec<u8>> },
    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/keys.yaml, Borne
    Keyring {
        entries: Vec<crate::types::SealEntry>,
    },
}

impl Keep {
    /// docs/spec/storage/outbox.md, Damaged
    pub fn decode(payload: &[u8], identity: &str, whole: bool) -> Result<Self, StorageError> {
        let Item {
            table,
            id,
            kind,
            created,
            fields,
            ..
        } = Item::alone(payload, identity)?;
        let value = |created: Option<f64>| {
            if !whole {
                return Ok(Value::Null);
            }
            let Ok(Value::Object(mut object)) = Value::decode(fields) else {
                return Err(unreadable("a kept item's value is not an object"));
            };
            if let Some(created) = created {
                object.insert("_creationTime".to_owned(), Value::Float64(created));
            }
            Ok(Value::Object(object))
        };
        let bytes = || if whole { fields.to_vec() } else { Vec::new() };
        Ok(match kind {
            ROW => Self::Row {
                value: value(Some(created))?,
                table,
                id,
            },
            GONE => Self::Gone { table, id },
            REJECTED => Self::Rejected {
                value: value(Some(created))?,
                id,
            },
            RETRACTED => Self::Retracted { id },
            JOB => Self::Job {
                value: value(None)?,
                id,
            },
            FRAME | UNFRAMED => {
                framed_of(&table, &id)?;
                Self::Framed {
                    record: (kind == FRAME).then(bytes),
                    table,
                    id,
                }
            }
            PUSHED | UNPUSHED => Self::Pushed {
                rooms: (kind == PUSHED).then(bytes),
                id,
            },
            PAIR => Self::Pair {
                table,
                from: id,
                to: String::from_utf8_lossy(fields).into_owned(),
            },
            KEYRING => Self::Keyring {
                entries: keyring(&id, if whole { fields } else { &[] })?,
            },
            _ => {
                let mut input = value::Reader::new(fields);
                let read = || -> Result<_, value::Refusal> {
                    let text = |input: &mut value::Reader<'_>| {
                        input.bool()?.then(|| input.str()).transpose()
                    };
                    Ok(Self::File {
                        content_type: text(&mut input)?,
                        url: text(&mut input)?,
                        created: input.i64()?,
                        size: input.u64()?,
                        id,
                    })
                };
                read().map_err(|_| unreadable("a kept file's meta does not read"))?
            }
        })
    }
}

impl Keep {
    /// docs/spec/storage/outbox.md, Kept
    #[must_use]
    pub fn key(&self) -> Option<(&str, &str)> {
        match self {
            Self::Row { table, id, .. }
            | Self::Gone { table, id }
            | Self::Framed { table, id, .. } => Some((table, id)),
            Self::Rejected { id, .. } | Self::Retracted { id } => Some(("", id)),
            Self::Job { id, .. } => Some((crate::keyspace::schedules::SCHEDULED_FUNCTIONS, id)),
            Self::Pushed { id, .. } => Some((PUSHES, id)),
            Self::File { .. } | Self::Pair { .. } | Self::Keyring { .. } => None,
        }
    }
}

pub struct Filed<'a> {
    pub id: &'a str,
    pub content_type: Option<&'a str>,
    pub url: Option<&'a str>,
    pub created: i64,
    pub size: u64,
}
