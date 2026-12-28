//! The keyed register against its Lean model (`lean/Embedded/Register.lean`, whose oracle
//! `lake exe oracle register` is `lean/Main.lean`): each fixture sequence's records folded through the
//! chunk core's keyed containers in each commit order, in rank order over it, and in each
//! device's arrival order, one line a sequence holding what the oracle's holds of those folds
//! (docs/spec/fields/conflicts.yaml, Framed). `plain` folds every record unframed, so no rank is
//! ever compared: it must differ from the oracle. A framed count states the floor of the greatest
//! reset at or above its name among the records of its causal past and its own earlier ops.
//!
//! The model's names are flat: `[field, s…]` names a register of `field`'s container, a strip of
//! `[field, k…]` resets every name `k` opens, and a name may hold a value while longer ones extend
//! it. In the container, a name is the path of its segments' JSON spellings: one another name
//! extends is a declared map, whose own value is its key [`OWN`]; one a sum reaches a count; any
//! other a plain key. A put assigns `[value, record]`, so the record that wrote it reads back; a
//! take unsets the name's own value, a strip the whole map, a sum counts. A framed record ranks
//! `(principal, stamp, chain, op)`, unframed at the stamp cap, the stamp the room rank's depth and
//! the chain its author; its writer and frame, and the ones a rotation gave its push, rank
//! nothing. A name's
//! floor is the greatest of its entry's and of every strip's above it, which is the one the core
//! compares a framed op against.

use std::collections::{BTreeMap, BTreeSet};

use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{self, Directory, Edit, Slots};
use sequence::chunk::map::Maps;
use sequence::chunk::op::Op;
use sequence::chunk::rank::{PRINCIPAL, Rank};
use sequence::chunk::router::Router;
use sequence::{Kind, SAFE, room};
use serde_json::{Map, Value as Json, json};
use value::Value;

use super::world::{Out, fault};

/// A declared map's own value.
const OWN: &str = "=";

/// Small, so a container splits and a strip spans chunks.
const BOUND: Bound = Bound {
    bytes: 96,
    chars: 4096,
    runs: Bound::RUNS,
};

struct Record {
    id: u64,
    rank: Option<Rank>,
    stamp: u64,
    chain: u64,
    before: Vec<u64>,
    ops: Vec<(String, Op)>,
}

impl Record {
    /// The resets among the first `end` ops, each its field, its path and the rank it floors at.
    fn resets(&self, end: usize) -> impl Iterator<Item = (&str, &[String], Rank)> {
        self.rank.into_iter().flat_map(move |rank| {
            self.ops
                .iter()
                .take(end)
                .enumerate()
                .filter_map(move |(at, (field, op))| {
                    let Op::Keyed {
                        path,
                        edit: Edit::Assign(_) | Edit::Unset,
                        ..
                    } = op
                    else {
                        return None;
                    };
                    // A fold numbers a record's ops within their field.
                    let index = self.ops.iter().take(at).filter(|(f, _)| f == field).count();
                    let index = u32::try_from(index).unwrap_or(u32::MAX);
                    Some((field.as_str(), path.as_slice(), rank.at(index)))
                })
        })
    }

    /// The ops, each framed count stating its floor among `records`.
    fn stated(&self, records: &[Self]) -> Vec<(String, Op)> {
        let mut ops = self.ops.clone();
        let Some(rank) = self.rank else {
            return ops;
        };
        for (at, (field, op)) in ops.iter_mut().enumerate() {
            if let Op::Keyed { path, edit, .. } = op
                && let Edit::Count(by) = *edit
            {
                let floor = records
                    .iter()
                    .filter(|record| self.before.contains(&record.id))
                    .flat_map(|record| record.resets(record.ops.len()))
                    .chain(self.resets(at))
                    .filter(|(reset, prefix, _)| *reset == field && path.starts_with(prefix))
                    .map(|(.., floor)| floor)
                    .max_by_key(|floor| rank.standing(Some(floor)));
                *edit = Edit::Over(by, floor);
            }
        }
        ops
    }
}

/// A fixture sequence's names: each field's flat names, the maps among them and the counts.
#[derive(Default)]
struct Schema {
    names: BTreeSet<(String, Vec<String>)>,
    maps: BTreeSet<(String, Vec<String>)>,
    counts: BTreeSet<(String, Vec<String>)>,
}

impl Schema {
    fn kind(&self, field: &str, prefix: &[String]) -> Kind {
        let mut fields: BTreeMap<String, Kind> = BTreeMap::new();
        for (owner, name) in self.maps.iter().chain(&self.counts) {
            if owner != field || name.len() != prefix.len() + 1 || !name.starts_with(prefix) {
                continue;
            }
            let Some(key) = name.last() else { continue };
            let kind = if self.maps.contains(&(owner.clone(), name.clone())) {
                self.kind(field, name)
            } else {
                Kind::Count
            };
            fields.insert(key.clone(), kind);
        }
        Kind::Map(fields.into_iter().collect())
    }

    /// The path a put or a take at `name` writes: a map's own value, or the name.
    fn own(&self, field: &str, name: &[String]) -> Vec<String> {
        let mut path = name.to_vec();
        if self.maps.contains(&(field.to_owned(), path.clone())) {
            path.push(OWN.to_owned());
        }
        path
    }
}

fn segments(name: &Json) -> Out<(String, Vec<String>)> {
    let parts = name.as_array().ok_or("a name that is not a list")?;
    let (field, rest) = parts.split_first().ok_or("an empty name")?;
    Ok((
        field.to_string(),
        rest.iter().map(Json::to_string).collect(),
    ))
}

fn value(json: &Json) -> Out<Value> {
    Ok(match json {
        Json::Null => Value::Null,
        Json::Bool(held) => Value::Boolean(*held),
        Json::Number(number) => Value::Int64(number.as_i64().ok_or("a value that is no int64")?),
        Json::String(text) => Value::String(text.clone()),
        Json::Array(items) => Value::Array(items.iter().map(value).collect::<Out<_>>()?),
        Json::Object(_) => return Err("an object value".to_owned()),
    })
}

fn json(value: &Value) -> Out<Json> {
    Ok(match value {
        Value::Null => Json::Null,
        Value::Boolean(held) => json!(held),
        Value::Int64(number) => json!(number),
        Value::String(text) => json!(text),
        Value::Array(items) => Json::Array(items.iter().map(json).collect::<Out<_>>()?),
        _ => return Err("a value the fixtures never write".to_owned()),
    })
}

fn padded<const N: usize>(text: &str) -> [u8; N] {
    let mut out = [0u8; N];
    for (into, byte) in out.iter_mut().zip(text.as_bytes()) {
        *into = *byte;
    }
    out
}

fn unpadded(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .to_owned()
}

fn int(record: &Json, key: &str) -> Out<u64> {
    record
        .get(key)
        .and_then(Json::as_u64)
        .ok_or_else(|| format!("a record without {key}"))
}

/// Every framed count's floor, stated from the records as decoded.
fn state(records: &mut [Record]) {
    let stated: Vec<_> = records
        .iter()
        .map(|record| record.stated(records))
        .collect();
    for (record, ops) in records.iter_mut().zip(stated) {
        record.ops = ops;
    }
}

struct Sequence {
    name: Json,
    schema: Schema,
    records: Vec<Record>,
    orders: Vec<Vec<u64>>,
    devices: Vec<(String, Vec<u64>)>,
}

fn ids(list: &Json) -> Out<Vec<u64>> {
    list.as_array()
        .ok_or("an order that is not a list")?
        .iter()
        .map(|id| {
            id.as_u64()
                .ok_or_else(|| "an id that is not a number".to_owned())
        })
        .collect()
}

/// The names every record's ops reach, the maps above them and the counts among them.
fn schema(listed: &[Json]) -> Out<Schema> {
    let mut schema = Schema::default();
    for record in listed {
        for op in record
            .get("ops")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
        {
            let (field, name) = segments(op.get(1).ok_or("an op without a name")?)?;
            for depth in 1..name.len() {
                schema.maps.insert((
                    field.clone(),
                    name.get(..depth).unwrap_or_default().to_vec(),
                ));
            }
            if op.get(0).and_then(Json::as_str) == Some("sum") {
                schema.counts.insert((field.clone(), name.clone()));
            }
            schema.names.insert((field, name));
        }
    }
    if let Some(both) = schema.counts.intersection(&schema.maps).next() {
        return Err(format!("{both:?} is both summed and extended"));
    }
    Ok(schema)
}

impl Sequence {
    fn decode(input: &Json, plain: bool) -> Out<Self> {
        let listed = input
            .get("records")
            .and_then(Json::as_array)
            .ok_or("a sequence without records")?;
        let schema = schema(listed)?;
        let mut records = Vec::new();
        for record in listed {
            let stamp = int(record, "L")?;
            let chain = int(record, "chain")?;
            let rank = match record.get("principal").and_then(Json::as_str) {
                Some(principal) if !plain && stamp < SAFE => Some(Rank::room(
                    padded::<PRINCIPAL>(principal),
                    room::Rank {
                        era: room::Era::default(),
                        depth: stamp,
                        author: room::Author {
                            account: u32::try_from(chain >> 32).unwrap_or(u32::MAX),
                            device: u32::try_from(chain & u64::from(u32::MAX)).unwrap_or(u32::MAX),
                        },
                        turn: 0,
                        op: 0,
                    },
                )),
                _ => None,
            };
            let mut ops = Vec::new();
            for op in record
                .get("ops")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                let (field, name) = segments(op.get(1).ok_or("an op without a name")?)?;
                let (path, edit) = match op.get(0).and_then(Json::as_str) {
                    Some("put") => {
                        let written = value(op.get(2).ok_or("a put without a value")?)?;
                        let by = Value::Int64(
                            i64::try_from(int(record, "id")?).map_err(|e| e.to_string())?,
                        );
                        (
                            schema.own(&field, &name),
                            Edit::Assign(Value::Array(vec![written, by])),
                        )
                    }
                    Some("take") => (schema.own(&field, &name), Edit::Unset),
                    Some("strip") => (name, Edit::Unset),
                    Some("sum") => (
                        name,
                        Edit::Count(
                            op.get(2)
                                .and_then(Json::as_i64)
                                .ok_or("a sum without an int")?,
                        ),
                    ),
                    other => return Err(format!("an op {other:?}")),
                };
                ops.push((
                    field,
                    Op::Keyed {
                        item: None,
                        path,
                        edit,
                    },
                ));
            }
            records.push(Record {
                id: int(record, "id")?,
                rank,
                stamp,
                chain,
                before: ids(record.get("before").ok_or("a record without before")?)?,
                ops,
            });
        }
        state(&mut records);
        let orders = input
            .get("orders")
            .and_then(Json::as_array)
            .ok_or("a sequence without orders")?
            .iter()
            .map(ids)
            .collect::<Out<_>>()?;
        let devices = input
            .get("devices")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
            .map(|(device, order)| Ok((device.clone(), ids(order)?)))
            .collect::<Out<_>>()?;
        Ok(Self {
            name: input.get("name").cloned().unwrap_or(Json::Null),
            schema,
            records,
            orders,
            devices,
        })
    }

    fn records(&self, order: &[u64]) -> Vec<&Record> {
        order
            .iter()
            .filter_map(|id| self.records.iter().find(|record| record.id == *id))
            .collect()
    }

    /// The fold of `records` in the order given, as the oracle prints a state.
    fn state(&self, records: &[&Record]) -> Out<Json> {
        let mut containers: BTreeMap<String, Container> = BTreeMap::new();
        for record in records {
            let mut fields: BTreeMap<&str, Vec<Op>> = BTreeMap::new();
            for (field, op) in &record.ops {
                fields.entry(field).or_default().push(op.clone());
            }
            for (field, ops) in fields {
                containers
                    .entry(field.to_owned())
                    .or_insert_with(|| Container::new(self.schema.kind(field, &[])))
                    .fold(record.rank, &ops)?;
            }
        }
        let mut out = Map::new();
        for (field, name) in &self.schema.names {
            let Some(container) = containers.get(field) else {
                continue;
            };
            let own = self.schema.own(field, name);
            let (written, by) = match container.slot(&own)?.and_then(|slot| slot.value.as_ref()) {
                None => (Json::Null, Json::Null),
                Some(Value::Array(pair)) => match pair.as_slice() {
                    [written, Value::Int64(by)] => (json(written)?, json!(by)),
                    _ => return Err("an entry that is not a put's pair".to_owned()),
                },
                Some(Value::Int64(sum)) => (json!(sum), Json::Null),
                Some(_) => return Err("an entry the harness never writes".to_owned()),
            };
            let floor = container.floor(&own)?;
            if written.is_null() && floor.is_none() {
                continue;
            }
            let floor = floor.map_or(Json::Null, |rank| {
                json!({
                    "principal": unpadded(&rank.principal),
                    "rank": [
                        rank.room.depth,
                        (u64::from(rank.room.author.account) << 32)
                            | u64::from(rank.room.author.device),
                        rank.op,
                    ],
                })
            });
            let mut key = Vec::new();
            for segment in std::iter::once(field).chain(name) {
                key.push(serde_json::from_str(segment).map_err(|error| error.to_string())?);
            }
            out.insert(
                Json::Array(key).to_string(),
                json!({ "value": written, "by": by, "floor": floor }),
            );
        }
        Ok(Json::Object(out))
    }

    fn line(&self) -> Out<Json> {
        let mut orders = Vec::new();
        for order in &self.orders {
            let records = self.records(order);
            let mut ranked = records.clone();
            ranked.sort_by_key(|record| (record.stamp, record.chain));
            orders.push(json!({
                "commit": order,
                "deployment": self.state(&records)?,
                "rank": self.state(&ranked)?,
            }));
        }
        let mut devices = Map::new();
        for (device, order) in &self.devices {
            devices.insert(device.clone(), self.state(&self.records(order))?);
        }
        Ok(json!({ "name": self.name, "orders": orders, "devices": devices }))
    }
}

#[derive(Default)]
struct Store {
    slots: BTreeMap<Inc, Slots>,
}

impl Chunks for Store {
    fn read(&mut self, inc: Inc) -> Result<sequence::chunk::codec::Chunk, sequence::Error> {
        Err(sequence::Error::missing(format!("chunk {inc}")))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        self.slots
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("keyed chunk {number}")))
    }
}

/// One field's keyed container, each record one fold.
struct Container {
    kind: Kind,
    directory: Directory,
    store: Store,
    next: Inc,
    version: u32,
}

impl Container {
    fn new(kind: Kind) -> Self {
        let mut store = Store::default();
        store.slots.insert(1, Slots::new(1, Vec::new()));
        Self {
            kind,
            directory: Directory::empty(1),
            store,
            next: 1,
            version: 1,
        }
    }

    fn fold(&mut self, rank: Option<Rank>, ops: &[Op]) -> Out<()> {
        let maps = Maps::default();
        let mut fold = Fold::new(Content::Keyed, Router::default(), &maps, &mut self.store)
            .keyed(self.directory.clone(), &self.kind);
        fold.ranked(rank);
        if let Some(refused) = fold.record(ops, &[0]).map_err(fault)? {
            return Err(fault(refused));
        }
        let folded = fold
            .finish(&BOUND, &mut self.next, self.version)
            .map_err(fault)?;
        for slots in folded.slots {
            self.store.slots.insert(slots.number, slots);
        }
        self.directory = folded.directory;
        self.version += 1;
        Ok(())
    }

    fn slot(&self, path: &[String]) -> Out<Option<&keyed::Slot>> {
        let name = keyed::name(path);
        let number = self.directory.find(&name).map_err(fault)?;
        Ok(self
            .store
            .slots
            .get(&number)
            .and_then(|slots| slots.slot(&name)))
    }

    /// The greatest of the floor at `path` and every strip's above it.
    fn floor(&self, path: &[String]) -> Out<Option<Rank>> {
        let mut floors = Vec::new();
        for depth in 1..path.len() {
            if let Some(slot) = self.slot(path.get(..depth).unwrap_or_default())?
                && slot.strip
            {
                floors.extend(slot.floor);
            }
        }
        floors.extend(self.slot(path)?.and_then(|slot| slot.floor));
        Ok(floors
            .into_iter()
            .max_by_key(|rank| (rank.principal, rank.room, rank.op)))
    }
}

/// `oracle <fixture> [plain]`: one line a sequence of the fixture.
pub(super) fn run(path: &str, flag: Option<&String>) -> Out<()> {
    let plain = match flag.map(String::as_str) {
        None => false,
        Some("plain") => true,
        Some(other) => return Err(format!("chunk oracle: no control {other}")),
    };
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let fixture: Json = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
    for input in fixture.as_array().ok_or("a fixture that is not a list")? {
        let sequence = Sequence::decode(input, plain)?;
        println!("{}", sequence.line()?);
    }
    Ok(())
}
