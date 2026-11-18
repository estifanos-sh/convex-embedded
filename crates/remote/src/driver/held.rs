//! The held fields' subscriptions (`arch/writers/wcutover-wire.md`, Pull): the `chunks`,
//! `status` and `markers` reads [`Held::wanted`] names, held open on `embedded:pull`, and each
//! session transition of their answers taken up whole by [`Held::transition`]. A query
//! [`Held::wanted`] stops naming closes; one whose arguments change (a chunk answer's control
//! version) goes as a fresh subscription.

use std::collections::BTreeMap;

use sequence::Writer;
use sequence::chunk::map::Map;
use sequence::chunk::router::Router;
use value::{Hex, Reader};

use super::session::Session;
use crate::{
    RemoteError, RemoteResult,
    codec::Object,
    fields::Fields,
    held::{Chunks, Code, Held, Marker, Page, Settled, Shape, Status, Transition, Version},
    protocol,
    sync::{FunctionResult, SubscriberId, Value},
};

/// What a transition settled, and what its transaction wrote: the commits that showed the views
/// it moved, and the `rejected` revisions it kept.
pub(crate) type Taken = (Vec<Settled>, storage::Written);

/// Each refused record of `settled` is kept as a `rejected` revision of its row, in the
/// transaction that refused it (docs/spec/fields/log.yaml, Settled).
pub(crate) fn reject(holds: &mut storage::Holds, settled: &[Settled]) {
    for settled in settled {
        let Settled::Refused {
            field,
            code,
            shown,
            mutation,
            ..
        } = settled
        else {
            continue;
        };
        let rejection = match code {
            Code::LimitExceeded => {
                storage::Rejection::Inadmissible(storage::Refusal::LimitExceeded)
            }
            Code::Rejected | Code::Invariant => storage::Rejection::Rejected,
        };
        holds.reject(storage::Rejected {
            field: field.clone(),
            shown: shown.clone(),
            mutation_id: mutation.id.clone(),
            time: mutation.time,
            rejection,
        });
    }
}

/// One read the held state holds open.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Chunks(String, Option<(u64, u64)>),
    Status([u8; sequence::WRITER], String),
    Markers([u8; sequence::WRITER]),
}

struct Open {
    subscriber: SubscriberId,
    taken: Option<u64>,
}

/// The reads open for the held fields, and each field's wire reference by its held name.
#[derive(Default)]
pub(crate) struct Watch {
    open: BTreeMap<Want, Open>,
    wired: BTreeMap<String, String>,
    /// Each marker the deployment named, by the number the held state knows it by.
    marks: BTreeMap<String, u64>,
    named: BTreeMap<u64, String>,
    /// How many transitions the held state took up, which the gates count.
    pub(crate) transitions: u64,
}

impl Watch {
    /// The deployment's ids of the markers the held state knows by `ids`.
    pub(crate) fn marked(&self, ids: &[u64]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.named.get(id).cloned())
            .collect()
    }

    /// The chunks a push answered for the held fields it folded in its write, each by the held
    /// name its wire reference was asked under; a reference no read named is no field held here.
    pub(crate) fn landed(
        &self,
        held: &Held,
        landed: Vec<(String, Value)>,
    ) -> RemoteResult<Vec<(String, Chunks)>> {
        let mut out = Vec::with_capacity(landed.len());
        for (field, value) in landed {
            let Some((name, _)) = self.wired.iter().find(|(_, wired)| **wired == field) else {
                continue;
            };
            out.push((name.clone(), chunks(value, held.writer)?));
        }
        Ok(out)
    }

    /// Takes up every answer that moved since the last turn as one transition, then holds open
    /// what the state now names. Answers the records that left pending, and the commits that
    /// showed the views the transition moved.
    pub(crate) fn turn(&mut self, session: &mut Session, held: &mut Held) -> RemoteResult<Taken> {
        let taken = self.take(session, held)?;
        self.hold(session, held)?;
        Ok(taken)
    }

    fn take(&mut self, session: &mut Session, held: &mut Held) -> RemoteResult<Taken> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        let mut transition = Transition {
            ts,
            ..Transition::default()
        };
        let mut moved = false;
        for (want, open) in &mut self.open {
            let stamp = session.base.latest_results().stamp(&open.subscriber);
            if stamp.is_none() || stamp == open.taken {
                continue;
            }
            open.taken = stamp;
            let Some(FunctionResult::Value(value)) = session.base.lift(open.subscriber) else {
                continue;
            };
            moved = true;
            match want {
                Want::Chunks(name, _) => {
                    transition
                        .chunks
                        .push((name.clone(), chunks(value, held.writer)?));
                }
                Want::Status(writer, name) => {
                    transition
                        .status
                        .push((Writer(*writer), name.clone(), status(value)?));
                }
                Want::Markers(writer) => {
                    let ids = (&mut self.marks, &mut self.named);
                    for marker in markers(value, Writer(*writer), &self.wired, ids)? {
                        transition.markers.push(marker);
                    }
                }
            }
        }
        if !moved {
            return Ok((Vec::new(), storage::Written::default()));
        }
        self.transitions += 1;
        let touched = held.touched(&transition);
        session.store.write(|store| {
            Ok(store.fields().held(&touched, |holds| {
                let settled = held
                    .transition(&mut holds.fields, transition)
                    .map_err(|error| storage::StorageError::Invariant(error.to_string()))?;
                reject(holds, &settled);
                Ok(settled)
            })?)
        })
    }

    fn hold(&mut self, session: &mut Session, held: &Held) -> RemoteResult<()> {
        let wanted = held.wanted();
        let mut named: Vec<(Want, Object)> = Vec::new();
        for (name, version) in &wanted.chunks {
            let Some(args) = self.chunks_args(session, name, held.writer, *version)? else {
                continue;
            };
            named.push((
                Want::Chunks(name.clone(), version.map(|v| (v.counter, v.nonce))),
                args,
            ));
        }
        for (writer, name) in &wanted.status {
            let Some(field) = self.wired.get(name) else {
                continue;
            };
            named.push((
                Want::Status(writer.0, name.clone()),
                Object::default()
                    .text("kind", "status")
                    .text("writer", &Hex::encode(&writer.0))
                    .text("field", field),
            ));
        }
        for writer in &wanted.markers {
            named.push((
                Want::Markers(writer.0),
                Object::default()
                    .text("kind", "markers")
                    .text("writer", &Hex::encode(&writer.0)),
            ));
        }
        let keep: Vec<&Want> = named.iter().map(|(want, _)| want).collect();
        let gone: Vec<Want> = self
            .open
            .keys()
            .filter(|want| !keep.contains(want))
            .cloned()
            .collect();
        for want in gone {
            if let Some(open) = self.open.remove(&want) {
                session.base.unsubscribe(open.subscriber);
            }
        }
        for (want, args) in named {
            if self.open.contains_key(&want) {
                continue;
            }
            let request = args
                .value("runtime", session.config.runtime.value())
                .finish();
            let args = ::value::Object::from([("request".to_owned(), request)]);
            let subscriber = session
                .base
                .subscribe(protocol::pull_function()?.into_udf_path(), args);
            self.open.insert(
                want,
                Open {
                    subscriber,
                    taken: None,
                },
            );
        }
        Ok(())
    }

    /// A `chunks` read of the held field `name`: its table, hosted row, name and wire reference,
    /// the writer asking, the device's control version, and the capability it holds.
    fn chunks_args(
        &mut self,
        session: &Session,
        name: &str,
        writer: Writer,
        version: Option<Version>,
    ) -> RemoteResult<Option<Object>> {
        let place = session.store.read(|store| {
            let (place, _) = store
                .fields()
                .held(&[], |holds| Ok(holds.places.get(name).cloned()))?;
            let Some(place) = place else {
                return Ok(None);
            };
            let row = super::dispatch::hosted_id_of(store, &place.table, &place.row)?
                .unwrap_or_else(|| place.row.clone());
            let grant = store
                .fields()
                .grant(&place.table, &place.row, &place.name)?;
            Ok(Some((place, row, grant)))
        })?;
        let Some((place, row, grant)) = place else {
            return Ok(None);
        };
        let field = storage::reference(&place.table, &row, &place.name);
        self.wired.insert(name.to_owned(), field.clone());
        let mut args = Object::default()
            .text("kind", "chunks")
            .text("table", &place.table)
            .text("rowId", &row)
            .text("name", &place.name)
            .text("field", &field)
            .text("writer", &Hex::encode(&writer.0));
        if let Some(version) = version {
            args = args.value("version", crate::push::version(version));
        }
        if let Some((cap, up_to)) = grant {
            args = args.text("cap", &cap).value("upTo", Value::Int64(up_to));
        }
        Ok(Some(args))
    }
}

fn version(value: Value) -> RemoteResult<Version> {
    let mut wire = Fields::exact(value, "held version", &["counter", "nonce"])?;
    let counter = wire.count("counter")?;
    let nonce = u64::from_str_radix(&wire.string("nonce")?, 16).map_err(|_| {
        RemoteError::protocol("embedded:pull held version nonce is not 16 hex digits")
    })?;
    Ok(Version { counter, nonce })
}

fn page(value: Value) -> RemoteResult<Page> {
    let mut wire = Fields::exact(value, "held row", &["version", "digest"])?;
    let row = wire.present("version").map(version).transpose()?;
    let digest = u128::from_str_radix(&wire.string("digest")?, 16)
        .map_err(|_| RemoteError::protocol("embedded:pull held digest is not hex"))?;
    Ok(Page { row, digest })
}

fn chunks(value: Value, writer: Writer) -> RemoteResult<Chunks> {
    let mut wire = Fields::exact(
        value,
        "chunks answer",
        &[
            "kind",
            "control",
            "row",
            "router",
            "directory",
            "nested",
            "chunks",
            "maps",
            "own",
            "status",
        ],
    )?;
    let page = page(wire.required("row")?)?;
    match wire.string("kind")?.as_str() {
        "unstarted" => Ok(Chunks::Unstarted { page }),
        "started" => {
            let control = version(wire.required("control")?)?;
            let router = wire.bytes("router")?;
            let mut containers = vec![Shape {
                address: Vec::new(),
                router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
                shelves: wire.present("directory").map(shelves).transpose()?,
            }];
            if wire.peek("nested").is_some() {
                for nested in wire.array("nested")? {
                    let mut nested = Fields::exact(
                        nested,
                        "nested container",
                        &["address", "router", "directory"],
                    )?;
                    let mut address = Vec::new();
                    for key in nested.array("address")? {
                        let Value::String(key) = key else {
                            return Err(undecoded("address"));
                        };
                        address.push(key);
                    }
                    let router = nested.bytes("router")?;
                    containers.push(Shape {
                        address,
                        router: Router::read(&mut Reader::new(&router))
                            .map_err(|_| undecoded("router"))?,
                        shelves: nested.present("directory").map(shelves).transpose()?,
                    });
                }
            }
            let mut docs = Vec::new();
            for chunk in wire.array("chunks")? {
                let mut chunk = Fields::exact(chunk, "chunk", &["inc", "chunk"])?;
                let inc = u32::try_from(chunk.count("inc")?).map_err(|_| undecoded("inc"))?;
                docs.push((inc, chunk.bytes("chunk")?));
            }
            let mut maps = Vec::new();
            if wire.peek("maps").is_some() {
                for map in wire.array("maps")? {
                    let Value::Bytes(bytes) = map else {
                        return Err(undecoded("map"));
                    };
                    maps.push(Map::read(&mut Reader::new(&bytes)).map_err(|_| undecoded("map"))?);
                }
            }
            let own = wire
                .optional_count("own")?
                .map(|own| u32::try_from(own).map_err(|_| undecoded("own")))
                .transpose()?;
            let status = counted(wire.required("status")?)?;
            Ok(Chunks::Started {
                control,
                page,
                writer,
                own,
                status,
                containers,
                docs,
                maps,
            })
        }
        _ => Err(RemoteError::protocol(
            "embedded:pull chunks answered neither unstarted nor started",
        )),
    }
}

fn shelves(value: Value) -> RemoteResult<Vec<u8>> {
    match value {
        Value::Bytes(bytes) => Ok(bytes),
        _ => Err(undecoded("shelves")),
    }
}

fn status(value: Value) -> RemoteResult<Option<Status>> {
    let mut wire = Fields::exact(value, "status answer", &["status"])?;
    Ok(wire.present("status").map(counted).transpose()?.flatten())
}

/// A writer's first unfolded row of a field, none where it has none.
fn counted(status: Value) -> RemoteResult<Option<Status>> {
    if status == Value::Null {
        return Ok(None);
    }
    let mut status = Fields::exact(status, "status", &["counter", "through"])?;
    let through = if status.peek("through").is_some() {
        Some(status.integer("through")?)
    } else {
        None
    };
    Ok(Some(Status {
        counter: status.integer("counter")?,
        through,
    }))
}

fn markers(
    value: Value,
    writer: Writer,
    wired: &BTreeMap<String, String>,
    (marks, named): (&mut BTreeMap<String, u64>, &mut BTreeMap<u64, String>),
) -> RemoteResult<Vec<Marker>> {
    let mut wire = Fields::exact(value, "markers answer", &["markers"])?;
    let mut out = Vec::new();
    for marker in wire.array("markers")? {
        let mut marker = Fields::exact(marker, "marker", &["id", "field", "flipped"])?;
        let wire = marker.string("id")?;
        let next = u64::try_from(marks.len()).unwrap_or(u64::MAX);
        let id = *marks.entry(wire.clone()).or_insert(next);
        named.entry(id).or_insert(wire);
        let field = marker.string("field")?;
        let Some(name) = wired
            .iter()
            .find_map(|(name, wire)| (*wire == field).then(|| name.clone()))
        else {
            continue;
        };
        let mut flipped = Vec::new();
        for flip in marker.array("flipped")? {
            let mut flip = Fields::exact(flip, "flipped record", &["counter", "code"])?;
            let counter = flip.integer("counter")?;
            let code = Code::decode(&flip.string("code")?).unwrap_or(Code::Rejected);
            flipped.push((counter, code));
        }
        out.push(Marker {
            id,
            writer,
            field: name,
            flipped,
        });
    }
    Ok(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded(what: &str) -> RemoteError {
    RemoteError::protocol(&format!(
        "embedded:pull held answer's {what} does not decode"
    ))
}
