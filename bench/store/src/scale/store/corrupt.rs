//! Corrupt slots and their recovery.
#![expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness reaches its store on one thread; a room's stream holds it by `Arc`"
)]

use crate::fixture::fresh;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use storage::{EmbeddedStore, Rejection, RemoteRowTarget, RemoteSettlementOutcome, StorageError};

use super::{NOTES, applied, io, note, notes, put, settle, upload};

/// `held` with its first `from` spelled `to`.
fn respelled(mut held: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    if let Some(at) = held.windows(from.len()).position(|bytes| bytes == from) {
        held.splice(at..at + from.len(), to.iter().copied());
    }
    held
}

/// The search index the `Headless` flaw damages.
const SEARCH: &str = "search";

/// The notes table with a search index over a `title` field.
fn searched() -> storage::StoreSchema {
    let mut schema = notes();
    let mut table = (*schema.tables[0]).clone();
    table.search_indexes.push(storage::IndexDef {
        name: SEARCH.to_owned(),
        fields: vec!["title".to_owned()],
        columns: None,
    });
    schema.tables = vec![Arc::new(table)];
    schema
}

/// A pushed insert of the row `at` holding `value` in `field`, by the mutation `mutation`.
fn inserted(
    store: &EmbeddedStore,
    (mutation, at): (&str, usize),
    field: &str,
    value: storage::Value,
) -> Result<(), StorageError> {
    store.run().start(storage::RunStart {
        device: false,
        args: Some(storage::Value::Object(value::Object::new())),
        call: None,
        push: Some(storage::RunPush {
            mutation_id: mutation.to_owned(),
            function: "notes:put".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: storage::Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })?;
    let mut row = value::Object::new();
    row.insert(field, value);
    store.run().write(
        &storage::RunWrite::Insert {
            table: NOTES.to_owned(),
            id: note(at),
            root: true,
        },
        super::ROOM,
        &storage::Value::Object(row).encode(),
    )?;
    store.run().finish(storage::RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: storage::RunEffects::default(),
        changes: false,
    })?;
    Ok(())
}

fn titled(store: &EmbeddedStore, at: usize) -> Result<(), StorageError> {
    inserted(
        store,
        ("titled", at),
        "title",
        storage::Value::String("needle".to_owned()),
    )
}

/// The vector index the `Unvectored` flaw damages.
const VECTOR: &str = "vector";

/// The notes table with a vector index of 2 dimensions over an `embedding` field.
fn vectored() -> storage::StoreSchema {
    let mut schema = notes();
    let mut table = (*schema.tables[0]).clone();
    table.vector_indexes.push(storage::VectorIndexDef {
        name: VECTOR.to_owned(),
        field: "embedding".to_owned(),
        dimensions: 2,
        filters: Vec::new(),
    });
    schema.tables = vec![Arc::new(table)];
    schema
}

/// The room whose kept frame the `Room` flaw damages.
const AUDIENCE: &str = "corrupt";

#[derive(Clone, Copy)]
pub enum Flaw {
    Block,
    /// A frame of the outbox's current file of calls with frames after it.
    Frame,
    /// The outbox's last frame.
    Tail,
    Arena,
    /// A document's stored value its codec refuses, under a tag that holds.
    Record,
    /// A document whose creation time holds but whose fields its codec refuses.
    Fields,
    /// A kept room frame its codec refuses.
    Room,
    /// A row's revision snapshot that decodes as no object.
    Snapshot,
    /// The outbox's current file of calls with a header of another format (docs/spec/storage/outbox.md,
    /// Frozen).
    Format,
    /// The same file with its first header copy left of this format and only its second written as
    /// another format's: copies that disagree on the format (docs/spec/storage/outbox.md, Version).
    Mixed,
    /// A queued push's envelope record its codec refuses, met as the push settles.
    Envelope,
    /// The store's count of sends, a bootstrap number its codec refuses.
    Sends,
    /// The partition's replica record its codec refuses.
    Replica,
    /// The cached identity state its codec refuses.
    Identity,
    /// A cached identity state naming another partition than the one the store holds active.
    Misidentified,
    /// A table's hosted number record its codec refuses, met as a write reads it.
    Hosted,
    /// The same record, met as the store notes a number the deployment named.
    Noted,
    /// A forward record beside a call that is not forwarded (docs/spec/storage/outbox.md,
    /// Forwarded), met as a carry reads it.
    Forwarded,
    /// A document an index entry names whose record is gone.
    Unbodied,
    /// A search index's postings whose heads are gone.
    Headless,
    /// A file body whose runs cover fewer chunks than its size.
    Runs,
    /// The store's count of sends, a number past its range.
    Unsent,
    /// The count of queued pushes, negative.
    Uncounted,
    /// A push's frames record keyed by no mutation id, met as a room restores.
    Unkeyed,
    /// A push's frames record under the room `AUDIENCE` holding another room's frame, met as a room
    /// restores.
    Misroomed,
    /// A push's frame whose header its codec refuses, met as the push settles.
    Unheadered,
    /// A push's list of the rooms it framed naming a room whose frames are gone, met as the push
    /// settles.
    Unroomed,
    /// A searched row's text that is no UTF-8, met as a staged row replaces it.
    Untexted,
    /// A vector row's element that is text in no UTF-8, met as a search scores it.
    Unvectored,
    /// A searched row's text turned to a float no canonical NaN spells, met as a staged row
    /// replaces it.
    Unspelled,
    /// A synced row's head that keeps its mapping whole but holds its revision and nothing after
    /// it, met as a result's unreturned read takes the row's hosted id.
    Unclocked,
}

impl Flaw {
    const fn label(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Frame => "frame",
            Self::Tail => "tail",
            Self::Arena => "arena",
            Self::Record => "record",
            Self::Fields => "fields",
            Self::Room => "room",
            Self::Snapshot => "snapshot",
            Self::Format => "format",
            Self::Mixed => "mixed",
            Self::Envelope => "envelope",
            Self::Sends => "sends",
            Self::Replica => "replica",
            Self::Identity => "identity",
            Self::Misidentified => "misidentified",
            Self::Hosted => "hosted",
            Self::Noted => "noted",
            Self::Forwarded => "forwarded",
            Self::Unbodied => "unbodied",
            Self::Headless => "headless",
            Self::Runs => "runs",
            Self::Unsent => "unsent",
            Self::Uncounted => "uncounted",
            Self::Unkeyed => "unkeyed",
            Self::Misroomed => "misroomed",
            Self::Unheadered => "unheadered",
            Self::Unroomed => "unroomed",
            Self::Untexted => "untexted",
            Self::Unvectored => "unvectored",
            Self::Unspelled => "unspelled",
            Self::Unclocked => "unclocked",
        }
    }
}

pub struct Recovery {
    pub answered: Option<&'static str>,
    /// Whether the call that met the flaw ended the instance.
    pub ended: bool,
    pub opens: u64,
    pub held: u64,
    pub applied: u64,
    pub refused: bool,
    /// Whether the instance that served again opened emptied.
    pub emptied: bool,
    pub work: lsm::counted::Tally,
}

pub(super) fn slot(path: &str, name: &str) -> Result<(String, Vec<u8>), StorageError> {
    for at in 0..48 {
        let file = if at == 0 {
            path.to_owned()
        } else {
            format!("{path}-{at}")
        };
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let named = bytes
            .get(4..8)
            .and_then(|len| <[u8; 4]>::try_from(len).ok())
            .and_then(|len| usize::try_from(u32::from_le_bytes(len)).ok())
            .and_then(|len| bytes.get(8..8 + len));
        if named == Some(name.as_bytes()) {
            return Ok((file, bytes));
        }
    }
    Err(StorageError::Invariant(format!("no slot names {name}")))
}

pub(super) fn slots(path: &str, prefix: &str) -> Vec<String> {
    (0..48)
        .filter_map(|at| {
            let file = if at == 0 {
                path.to_owned()
            } else {
                format!("{path}-{at}")
            };
            let bytes = std::fs::read(&file).ok()?;
            let len =
                usize::try_from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
            bytes
                .get(8..8 + len)
                .filter(|name| name.starts_with(prefix.as_bytes()))
                .map(|_| file)
        })
        .collect()
}

pub(super) fn flip(file: &str, bytes: &mut [u8], at: usize) -> Result<(), StorageError> {
    let byte = bytes.get_mut(at).ok_or_else(|| {
        StorageError::Invariant("the probe's damage lies past the file".to_owned())
    })?;
    *byte ^= 0xff;
    std::fs::write(file, bytes).map_err(|error| io(&error))
}

pub(super) const SLOT: usize = 4096;
/// docs/spec/storage/outbox.md, Version: the second header copy's offset.
const COPY: usize = 16 * 1024;

/// The current file of calls beside the store at `path`, the one whose header names the later
/// epoch, and where each of its frames starts (docs/spec/storage/outbox.md, Version and Frame).
fn calls(path: &str) -> Result<(String, Vec<u8>, Vec<usize>), StorageError> {
    let epoch = |bytes: &[u8]| {
        bytes
            .get(12..20)
            .and_then(|word| <[u8; 8]>::try_from(word).ok())
            .map(u64::from_be_bytes)
    };
    let (file, bytes) = (0..2)
        .map(|at| format!("{path}-outbox-{at}"))
        .filter_map(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes)))
        .filter(|(_, bytes)| epoch(bytes).is_some())
        .max_by_key(|(_, bytes)| epoch(bytes))
        .ok_or_else(|| StorageError::Invariant("the image holds no file of calls".to_owned()))?;
    let mut frames = Vec::new();
    let mut at = storage::outbox::FRAMES;
    while let Some(length) = bytes
        .get(at..at + 4)
        .and_then(|length| <[u8; 4]>::try_from(length).ok())
        .map(u32::from_be_bytes)
        .filter(|&length| length > 0)
    {
        frames.push(at);
        at += 4 + lsm::NONCE + length as usize + lsm::TAG;
    }
    Ok((file, bytes, frames))
}

/// Writes the current file of calls' header copies at `copies` as format 10's: byte 8 `0x0A`, the
/// checksum of bytes 0–31 taken again, so each is a valid copy of another format
/// (docs/spec/storage/outbox.md, Version, Frozen).
fn reformat(path: &str, copies: &[usize]) -> Result<(), StorageError> {
    let (file, mut bytes, _) = calls(path)?;
    for &at in copies {
        let header = bytes.get_mut(at..at + 36).ok_or_else(|| {
            StorageError::Invariant("the file of calls lacks a header copy".to_owned())
        })?;
        header[8] = 0x0A;
        let sum = lsm::checksum(&header[..32]);
        header[32..].copy_from_slice(&sum.to_be_bytes());
    }
    std::fs::write(file, &bytes).map_err(|error| io(&error))
}

pub(super) fn arena(path: &str) -> Result<(), StorageError> {
    for name in ["store.blob.0", "store.blob.1"] {
        let (file, mut bytes) = slot(path, name)?;
        if bytes.len() > SLOT + lsm::NONCE + 8 {
            return flip(&file, &mut bytes, SLOT + lsm::NONCE + 6);
        }
    }
    Err(StorageError::Invariant(
        "no arena holds a record".to_owned(),
    ))
}

pub(super) fn file(store: &EmbeddedStore, at: usize) -> Result<u64, StorageError> {
    upload(store, at)?;
    let id = crate::fixture::minted("_storage", at);
    let meta = store
        .file()
        .read(&id)?
        .ok_or_else(|| StorageError::Invariant("the stored file is gone".to_owned()))?;
    Ok(store
        .file()
        .body(&meta.sha256)?
        .ok_or_else(|| StorageError::Invariant("the stored file has no body".to_owned()))?
        .content)
}

pub(super) fn chunk(store: &EmbeddedStore, content: u64) -> Result<bool, StorageError> {
    let mut out = vec![0; storage::CHUNK_ROOM];
    store
        .file()
        .read_chunk(content, 0, &mut out, &mut |_, _| {})
}

pub(super) fn carried(carried: &[storage::Carried], prefix: &str) -> u64 {
    carried
        .iter()
        .filter(|call| call.id.starts_with(prefix))
        .count() as u64
}

pub(super) fn damage(
    dir: &Path,
    written: &str,
    store: EmbeddedStore,
    flaw: Flaw,
    image: &str,
) -> Result<String, StorageError> {
    let path = if matches!(flaw, Flaw::Frame | Flaw::Tail) {
        let image = fresh(dir, image);
        for entry in std::fs::read_dir(Path::new(written).parent().unwrap_or(dir))
            .map_err(|error| io(&error))?
        {
            let entry = entry.map_err(|error| io(&error))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = name.strip_prefix("store") {
                std::fs::copy(entry.path(), format!("{image}{rest}"))
                    .map_err(|error| io(&error))?;
            }
        }
        store.close()?;
        image
    } else {
        store.close()?;
        written.to_owned()
    };
    drop(store);
    match flaw {
        Flaw::Frame | Flaw::Tail => {
            let (file, mut bytes, frames) = calls(&path)?;
            let target = match flaw {
                Flaw::Tail => frames.last(),
                _ => frames.get(frames.len() / 2),
            }
            .ok_or_else(|| StorageError::Invariant("the outbox holds no frame".to_owned()))?;
            flip(&file, &mut bytes, target + 4 + lsm::NONCE)?;
        }
        Flaw::Arena => arena(&path)?,
        Flaw::Format => reformat(&path, &[0, COPY])?,
        Flaw::Mixed => reformat(&path, &[COPY])?,
        Flaw::Block
        | Flaw::Record
        | Flaw::Fields
        | Flaw::Room
        | Flaw::Snapshot
        | Flaw::Envelope
        | Flaw::Sends
        | Flaw::Replica
        | Flaw::Identity
        | Flaw::Misidentified
        | Flaw::Hosted
        | Flaw::Noted
        | Flaw::Forwarded
        | Flaw::Unbodied
        | Flaw::Headless
        | Flaw::Runs
        | Flaw::Unsent
        | Flaw::Uncounted
        | Flaw::Unkeyed
        | Flaw::Misroomed
        | Flaw::Unheadered
        | Flaw::Unroomed
        | Flaw::Untexted
        | Flaw::Unvectored
        | Flaw::Unspelled
        | Flaw::Unclocked => {}
    }
    Ok(path)
}

/// Opens the store at `path` with the next seed of `entropy`, as the core's reopen draws each
/// open's: one drawn again mints the emptied store the id of the store it replaced, whose batches
/// the outbox still holds.
fn keyed(
    path: &str,
    entropy: &mut value::Entropy,
    now: value::Time,
) -> Result<EmbeddedStore, StorageError> {
    EmbeddedStore::open(
        path,
        "selector",
        "identity",
        entropy.read(),
        crate::KEY,
        now,
    )
}

/// Meets `flaw` with the instance open over the damaged image: the error the call that met it
/// answered, if one did.
#[expect(clippy::too_many_lines, reason = "docs/spec/storage/end.md, Corrupt")]
fn meet(
    store: &Arc<EmbeddedStore>,
    path: &str,
    flaw: Flaw,
    content: u64,
) -> Result<Option<StorageError>, StorageError> {
    Ok(match flaw {
        Flaw::Block => {
            for segment in slots(path, "store.segment.") {
                let mut bytes = std::fs::read(&segment).map_err(|error| io(&error))?;
                for at in (SLOT..bytes.len()).step_by(512) {
                    bytes[at] ^= 0xff;
                }
                std::fs::write(&segment, &bytes).map_err(|error| io(&error))?;
            }
            store.outbox().carry(&[], &[]).err()
        }
        Flaw::Arena => chunk(store, content).err(),
        Flaw::Record => {
            store.migration().prepare(&notes())?;
            store.remade(NOTES, &note(0), &mut |_| Some(vec![0; 3]))?;
            store.doc().image(NOTES, &note(0)).err()
        }
        Flaw::Fields => {
            store.migration().prepare(&notes())?;
            let mut value = 1.5_f64.to_bits().to_be_bytes().to_vec();
            value.extend([0xff; 3]);
            store.remade(NOTES, &note(0), &mut |_| Some(value.clone()))?;
            store
                .step(&mut |step| step.doc().image(NOTES, &note(0)).map(drop))
                .err()
        }
        Flaw::Room => {
            store.migration().prepare(&notes())?;
            store.misframed(AUDIENCE)?;
            let mut stream = room(store);
            store.step(&mut |_| stream.restore(None).map(drop)).err()
        }
        Flaw::Snapshot => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            let seq = put(store, "snapshot", at)?;
            store.unsnapshotted(NOTES, &note(at))?;
            store
                .step(&mut |_| {
                    settle(
                        store,
                        "snapshot",
                        seq,
                        RemoteSettlementOutcome::Rejected {
                            rejection: Rejection::Rejected,
                            schedules: Vec::new(),
                            targets: vec![RemoteRowTarget {
                                table: NOTES,
                                local_document_id: note(at).into(),
                                retain: true,
                            }],
                            projections: Vec::new(),
                        },
                    )
                })
                .err()
        }
        Flaw::Envelope => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            let seq = put(store, "envelope", at)?;
            store.unenveloped("envelope")?;
            store
                .step(&mut |_| {
                    settle(
                        store,
                        "envelope",
                        seq,
                        RemoteSettlementOutcome::Rejected {
                            rejection: Rejection::Rejected,
                            schedules: Vec::new(),
                            targets: Vec::new(),
                            projections: Vec::new(),
                        },
                    )
                })
                .err()
        }
        Flaw::Sends => {
            store.migration().prepare(&notes())?;
            store.unnumbered(b"x")?;
            store.step(&mut |_| store.replica().sends().map(drop)).err()
        }
        Flaw::Replica => {
            store.migration().prepare(&notes())?;
            store.unreplicated()?;
            store.step(&mut |_| store.replica().root().map(drop)).err()
        }
        Flaw::Identity => {
            store.migration().prepare(&notes())?;
            store.unidentified()?;
            store.step(&mut |_| store.identity().user().map(drop)).err()
        }
        Flaw::Misidentified => {
            store.migration().prepare(&notes())?;
            store.misidentified()?;
            store.step(&mut |_| store.identity().user().map(drop)).err()
        }
        Flaw::Hosted => {
            store.migration().prepare(&notes())?;
            store.unhosted(NOTES)?;
            store
                .step(&mut |_| store.id().hosted().number(NOTES).map(drop))
                .err()
        }
        Flaw::Noted => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            put(store, "noted", at)?;
            store.unhosted(NOTES)?;
            let named = [storage::RemoteIdMap {
                table: NOTES.to_owned(),
                server_document_id: super::convex_id(at),
                local_document_id: note(at),
            }];
            store.step(&mut |_| store.id().name(&named).map(drop)).err()
        }
        Flaw::Forwarded => {
            store.migration().prepare(&notes())?;
            store.unforwarded("forwarded")?;
            store
                .step(&mut |_| store.outbox().carry(&[], &[]).map(drop))
                .err()
        }
        Flaw::Unbodied => {
            store.migration().prepare(&notes())?;
            store.remade(NOTES, &note(0), &mut |_| None)?;
            let spec = storage::ReadSpec {
                table: NOTES.to_owned(),
                index: None,
                bounds: None,
                order: storage::Order::Asc,
                page_size: None,
                resume_after_key: None,
            };
            store
                .step(&mut |_| store.doc().page().read(&spec).map(drop))
                .err()
        }
        Flaw::Headless => {
            store.migration().prepare(&searched())?;
            titled(store, 1 << 20)?;
            store.unheaded(NOTES, SEARCH)?;
            let spec = storage::SearchSpec {
                table: NOTES.to_owned(),
                index: SEARCH.to_owned(),
                query: "needle".to_owned(),
                ..storage::SearchSpec::default()
            };
            store
                .step(&mut |_| store.doc().search().read(&spec, 0).map(drop))
                .err()
        }
        Flaw::Runs => {
            store.unrun(content)?;
            let mut out = vec![0; storage::CHUNK_ROOM];
            store
                .step(&mut |_| {
                    store
                        .file()
                        .read_chunk(content, 1, &mut out, &mut |_, _| {})
                        .map(drop)
                })
                .err()
        }
        Flaw::Unsent => {
            store.migration().prepare(&notes())?;
            store.unnumbered(b"-1")?;
            store.step(&mut |_| store.replica().sends().map(drop)).err()
        }
        Flaw::Uncounted => {
            store.migration().prepare(&notes())?;
            store.uncounted()?;
            store
                .step(&mut |_| store.remote().pending().read().map(drop))
                .err()
        }
        Flaw::Unkeyed => {
            store.migration().prepare(&notes())?;
            let mut stream = room(store);
            store.unframed(stream.name(), &[0xff], &[])?;
            store.step(&mut |_| stream.restore(None).map(drop)).err()
        }
        Flaw::Misroomed => {
            store.migration().prepare(&notes())?;
            let mut stream = room(store);
            store.misroomed(stream.name(), b"misroomed")?;
            store.step(&mut |_| stream.restore(None).map(drop)).err()
        }
        Flaw::Unheadered => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            let seq = put(store, "unheadered", at)?;
            store.unframed(AUDIENCE, b"unheadered", &[0xff; 3])?;
            store.step(&mut |_| applied(store, "unheadered", seq)).err()
        }
        Flaw::Unroomed => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            let seq = put(store, "unroomed", at)?;
            store.unroomed(AUDIENCE, b"unroomed")?;
            store.step(&mut |_| applied(store, "unroomed", seq)).err()
        }
        Flaw::Untexted | Flaw::Unspelled => {
            store.migration().prepare(&searched())?;
            let at = 1 << 20;
            titled(store, at)?;
            let (from, to) = if matches!(flaw, Flaw::Untexted) {
                (b"needle".to_vec(), b"needl\xff".to_vec())
            } else {
                let mut nan = vec![value::Tag::FLOAT64];
                nan.extend((value::Tag::NAN | 1).to_le_bytes());
                ([&[value::Tag::STRING, 6][..], b"needle"].concat(), nan)
            };
            store.remade(NOTES, &note(at), &mut |held| {
                Some(respelled(held?, &from, &to))
            })?;
            let mut row = value::Object::new();
            row.insert("title", storage::Value::String("other".to_owned()));
            let fields = storage::Value::Object(row).encode();
            let spec = storage::SearchSpec {
                table: NOTES.to_owned(),
                index: SEARCH.to_owned(),
                query: "needle".to_owned(),
                staged: vec![storage::SearchRow {
                    id: note(at),
                    creation_time: 0.0,
                    fields: &fields,
                }],
                ..storage::SearchSpec::default()
            };
            store
                .step(&mut |_| store.doc().search().read(&spec, 0).map(drop))
                .err()
        }
        Flaw::Unvectored => {
            store.migration().prepare(&vectored())?;
            let at = 1 << 20;
            let embedding = storage::Value::Array(vec![
                storage::Value::Float64(1.0),
                storage::Value::Float64(2.0),
            ]);
            inserted(store, ("vectored", at), "embedding", embedding)?;
            let mut float = vec![value::Tag::ARRAY, 2, value::Tag::FLOAT64];
            float.extend(1.0_f64.to_le_bytes());
            let mut text = vec![value::Tag::ARRAY, 2, value::Tag::STRING, 7];
            text.extend([0xff; 7]);
            store.remade(NOTES, &note(at), &mut |held| {
                Some(respelled(held?, &float, &text))
            })?;
            let spec = storage::VectorSpec {
                table: NOTES.to_owned(),
                index: VECTOR.to_owned(),
                vector: vec![1.0, 2.0],
                limit: 1,
                filter: Vec::new(),
            };
            store
                .step(&mut |_| store.doc().vector().search(&spec).map(drop))
                .err()
        }
        Flaw::Unclocked => {
            store.migration().prepare(&notes())?;
            let at = 1 << 20;
            let seq = put(store, "unclocked", at)?;
            let mut row = value::Object::new();
            row.insert("_creationTime", storage::Value::Float64(1.0));
            settle(
                store,
                "unclocked",
                seq,
                RemoteSettlementOutcome::Applied {
                    ids: vec![storage::RemoteIdMap {
                        table: NOTES.to_owned(),
                        server_document_id: super::convex_id(at),
                        local_document_id: note(at),
                    }],
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: vec![storage::AuthoritativeRow {
                        pairs: storage::Packed::default(),
                        table: NOTES.to_owned(),
                        local_document_id: Some(note(at)),
                        server_document_id: super::convex_id(at),
                        plain_hash: "h".to_owned(),
                        row: Some(value::Shared::from(&storage::Value::Object(row))),
                        logical_clock: Some(1),
                        received_time: 1,
                    }],
                    revisions: Arc::from(Vec::new()),
                    committed_at: Some(1),
                },
            )?;
            if !store.unclocked(NOTES, &note(at))? {
                return Err(StorageError::Invariant(
                    "the settled row holds no head".to_owned(),
                ));
            }
            store
                .step(&mut |_| {
                    store
                        .result()
                        .withheld(&[(NOTES, &note(at))], Some(&|_| true))
                        .map(drop)
                })
                .err()
        }
        Flaw::Frame | Flaw::Tail | Flaw::Format | Flaw::Mixed => None,
    })
}

/// A stream of the room `AUDIENCE` over `store` with no member, as a reopen seats one before it restores
/// what the store keeps of the room (docs/spec/storage/durability.md, Savepoint).
fn room(store: &Arc<EmbeddedStore>) -> remote::link::room::Stream {
    let rule: remote::link::room::Rule = std::rc::Rc::new(
        |_: &remote::link::room::Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
    );
    remote::link::room::Stream::new(
        (
            Arc::clone(store),
            remote::link::room::Scope::Audience {
                audience: AUDIENCE.to_owned(),
            },
        ),
        [0; 32],
        [0; 32],
        sequence::room::Author {
            account: 1,
            device: 1,
        },
        &[0; 32],
        &[],
        (BTreeMap::new(), rule),
    )
}

/// The refusal a member's link answers when its far end sends a frame no room message decodes
/// (docs/spec/sync/peers.yaml, Bounded; docs/spec/errors/codes.yaml, `PeerRefused`).
pub fn undecodable(dir: &Path) -> Result<Option<&'static str>, StorageError> {
    let written = fresh(dir, "scale-corrupt-undecodable");
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let store = Arc::new(keyed(&written, &mut entropy, inputs.now)?);
    store.migration().prepare(&notes())?;
    let key = [2; 32];
    let rule: remote::link::room::Rule = std::rc::Rc::new(
        |_: &remote::link::room::Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false),
    );
    let mut stream = remote::link::room::Stream::new(
        (
            Arc::clone(&store),
            remote::link::room::Scope::Audience {
                audience: AUDIENCE.to_owned(),
            },
        ),
        [0; 32],
        [0; 32],
        sequence::room::Author {
            account: 1,
            device: 1,
        },
        &[0; 32],
        &[remote::link::room::Member {
            root: [3; 32],
            admitted: [3; 32],
            devices: vec![remote::link::room::Device {
                key,
                author: sequence::room::Author {
                    account: 2,
                    device: 1,
                },
            }],
            removed: Vec::new(),
        }],
        (BTreeMap::new(), rule),
    );
    drop(stream.linked(1, &key)?);
    let mut frame = value::Writer::new();
    frame.u64(1);
    frame.raw(&[0xff]);
    drop(stream.bytes(1, &frame.finish())?);
    Ok(stream.effects().find_map(|out| out.refusal()))
}

/// The blocks a close holds once its own write met a replica record its codec refuses, read from a
/// segment over `n` rows at rest, and ended and freed the instance; `None` when the close did not
/// end it.
pub fn close_held(dir: &Path, n: usize) -> Result<Option<usize>, StorageError> {
    let written = fresh(dir, &format!("scale-corrupt-close-held-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let store = keyed(&written, &mut entropy, inputs.now)?;
    store.migration().prepare(&notes())?;
    store.replica().arm()?;
    store.replica().fence()?;
    for at in 0..n {
        let mutation = format!("done{at}");
        let seq = put(&store, &mutation, at)?;
        applied(&store, &mutation, seq)?;
    }
    for at in 0..80 {
        inserted(
            &store,
            (&format!("fill{at}"), n + at),
            "body",
            storage::Value::Bytes(vec![7; 64 * 1024]),
        )?;
    }
    store.unreplicated()?;
    while store.maintenance().idle()? {}
    drop(store);
    let store = keyed(&written, &mut entropy, inputs.now)?;
    store.close_step().ok();
    Ok(store.ended().then(|| store.maintenance().close_held()))
}

/// The core's close and reopen of an ended instance, played with the instance still held.
pub fn corrupt(dir: &Path, n: usize, flaw: Flaw) -> Result<Recovery, StorageError> {
    let label = flaw.label();
    let written = fresh(dir, &format!("scale-corrupt-{label}-{n}"));
    let inputs = crate::fixture::inputs::Inputs::open(&written)?;
    let mut entropy = value::Entropy::new(inputs.entropy);
    let mut open = |path: &str| keyed(path, &mut entropy, inputs.now);
    let store = open(&written)?;
    store.migration().prepare(&notes())?;
    let content = file(&store, 0)?;
    for at in 0..n {
        put(&store, &format!("held{at}"), at)?;
        store.wal().fence_write()?;
    }
    for at in 0..n {
        let mutation = format!("done{at}");
        let seq = put(&store, &mutation, n + at)?;
        applied(&store, &mutation, seq)?;
        store.wal().fence_write()?;
    }
    put(&store, "last", 2 * n)?;
    store.wal().fence_write()?;
    let path = damage(
        dir,
        &written,
        store,
        flaw,
        &format!("scale-corrupt-{label}-{n}-image"),
    )?;
    let mut before = storage::FILES.read();
    let (mut opens, mut answered, mut ended) = (1, None, false);
    let mut store = Arc::new(open(&path)?);
    let met = meet(&store, &path, flaw, content)?;
    if let Some(error) = met {
        answered = Some(error.code());
        ended = store.ended();
    }
    if ended {
        store.close_step().ok();
        let ended = store;
        before = storage::FILES.read();
        store = Arc::new(open(&path)?);
        drop(ended);
        opens += 1;
    }
    let emptied = store.emptied();
    let calls = store.outbox().carry(&[], &[])?.replays;
    let after = storage::FILES.read();
    let work =
        before
            .iter()
            .zip(after)
            .fold(lsm::counted::Tally::default(), |sum, (before, after)| {
                let done = after.since(*before);
                lsm::counted::Tally {
                    writes: sum.writes + done.writes,
                    bytes: sum.bytes + done.bytes,
                    syncs: sum.syncs + done.syncs,
                    reads: sum.reads + done.reads,
                    fetched: sum.fetched + done.fetched,
                    ..sum
                }
            });
    store.migration().prepare(&notes())?;
    let content = file(&store, 1)?;
    arena(&path)?;
    let again = chunk(&store, content).is_err() && store.ended();
    store.close_step().ok();
    let refused = again
        && open(&path)
            .err()
            .is_some_and(|error| error.code() == "EMBEDDED_STORE_ENDED");
    drop(store);
    Ok(Recovery {
        answered,
        ended,
        opens,
        held: carried(&calls, "held"),
        applied: carried(&calls, "done"),
        refused,
        emptied,
        work,
    })
}
