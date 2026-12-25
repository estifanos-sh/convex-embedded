//! docs/spec/storage/outbox.md, Frozen, Key, Batch, Version
//! docs/spec/sync/upgrade.yaml, Carried
#![cfg_attr(
    not(feature = "counters"),
    expect(
        unreachable_pub,
        reason = "the bench's probes reach these through `counters` (bench/store/src/probe.rs)"
    )
)]
#![cfg_attr(
    feature = "counters",
    expect(
        clippy::must_use_candidate,
        clippy::should_implement_trait,
        reason = "the probes' hooks, public only with `counters`"
    )
)]

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::{Arc, Weak};

use lsm::{Cipher, Data, Kind, NONCE, TAG};
use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value};

use crate::error::StorageError;
use crate::json;
use crate::push::Image;
use crate::types::SealedImage;

/// docs/spec/storage/outbox.md, Version
const VERSION: u8 = 28;
/// docs/spec/storage/outbox.md, Records
const SETTLED: u8 = 3;
const SETTLED_TEXT: usize = "{\"settled\":[]}".len();
const BOUND: u8 = 4;
const KEPT: u8 = 5;
/// docs/spec/storage/outbox.md, Coded
const CODED: u8 = 7;
/// docs/spec/storage/outbox.md, Base
const BASED: u8 = 8;
/// docs/spec/storage/outbox.md, Kept
const ITEM: u8 = 9;
/// docs/spec/storage/outbox.md, Batch
fn unpacked(packed: &[u8]) -> Result<Vec<u8>, StorageError> {
    let (block, size) = packed
        .split_last_chunk::<4>()
        .ok_or_else(|| unreadable("a batch lacks its length"))?;
    lsm::unpack(block, u32::from_be_bytes(*size) as usize).map_err(io)
}

/// docs/spec/storage/outbox.md, Records
const PRIVATE: u8 = 0x80;
/// docs/spec/storage/outbox.md, Batch
const STORE: u8 = 0x80;
const BATCH: u8 = 0x81;
/// docs/spec/storage/outbox.md, Records
const RECORD: usize = 5;
pub const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// docs/spec/storage/outbox.md, Version
pub const HEADER: usize = 36;
/// docs/spec/storage/outbox.md, Version
pub const SEALED_HEADER: usize = HEADER + 16 + NONCE + TAG;
/// docs/spec/storage/outbox.md, Version
const SHUT_HEADER: usize = SEALED_HEADER + 8;
/// docs/spec/storage/outbox.md, Version
pub const COPY: usize = 16 * 1024;
/// docs/spec/storage/outbox.md, Version
#[cfg_attr(
    not(feature = "counters"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const FRAMES: usize = COPY + SHUT_HEADER;
/// docs/spec/storage/outbox.md, Frame
pub const HEAD: usize = 4 + NONCE;
/// docs/spec/storage/outbox.md, Frame
pub const AROUND: usize = HEAD + TAG;
/// docs/spec/storage/maintenance.md, Growth
#[cfg_attr(
    not(feature = "counters"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const RESERVE: usize = 64 * 1024;
/// docs/spec/storage/outbox.md, Append
const PIECE: usize = 64 * 1024;

/// docs/spec/storage/outbox.md, Frame
#[derive(Clone, Copy)]
pub enum Place {
    Calls(u64),
    Kept(u8),
    /// docs/spec/storage/outbox.md, Damaged
    Carried(u8),
}

/// docs/spec/storage/outbox.md, Frame
#[derive(Clone)]
pub struct Seal {
    pub cipher: Arc<Cipher>,
    id: [u8; 16],
    place: Place,
}

impl Seal {
    pub fn data(&self, at: u64) -> Data {
        self.placed(self.place, at)
    }

    fn placed(&self, place: Place, at: u64) -> Data {
        let at = at.to_be_bytes();
        match place {
            Place::Calls(epoch) => {
                Data::new(Kind::Outbox, &self.id, &[&[1], &epoch.to_be_bytes(), &at])
            }
            Place::Kept(file) => Data::new(Kind::Outbox, &self.id, &[&[2, file], &at]),
            Place::Carried(file) => Data::new(Kind::Outbox, &self.id, &[&[3, file], &at]),
        }
    }
}

pub struct Laid<'a> {
    at: u64,
    pub bytes: &'a [u8],
    head: usize,
    tail: usize,
}

impl<'a> Laid<'a> {
    fn payload(&self) -> &'a [u8] {
        &self.bytes[self.head..self.bytes.len() - self.tail]
    }

    const fn length(&self) -> u64 {
        self.bytes.len() as u64
    }
}

/// docs/spec/storage/outbox.md, Files
#[must_use]
pub fn names(path: &str) -> [String; 4] {
    crate::files::Files::OUTBOX.map(|suffix| format!("{path}-{suffix}"))
}

/// docs/spec/fields/sealed.yaml, Laid
pub const LAID: &str = "$laid";

/// docs/spec/fields/sealed.yaml, Laid
#[must_use]
pub fn marks(args: &value::Object) -> Vec<(String, value::Value)> {
    args.iter()
        .filter_map(|(name, field)| match field {
            value::Value::Object(mark) if mark.len() == 1 => {
                Some((name.to_owned(), mark.get(LAID)?.clone()))
            }
            _ => None,
        })
        .collect()
}

/// docs/spec/fields/sealed.yaml, Laid
#[must_use]
pub fn typed(laid: value::Value) -> Option<value::Value> {
    match laid {
        value::Value::Array(kept) => match <[value::Value; 1]>::try_from(kept) {
            Ok([plain]) => Some(plain),
            Err(kept) => match <[value::Value; 2]>::try_from(kept) {
                Ok([value::Value::Null, typed]) => Some(typed),
                _ => None,
            },
        },
        _ => None,
    }
}

/// docs/spec/storage/lifecycle.yaml, Shut
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shut {
    Open,
    Closed { end: u64 },
}

pub fn checksum(bytes: &[u8]) -> u32 {
    lsm::checksum(bytes)
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn unreadable(detail: &str) -> StorageError {
    StorageError::Outbox(format!(
        "the outbox cannot be read: {detail}; it was preserved"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn oversized() -> StorageError {
    StorageError::Outbox("a frame is past the 4 GiB a frame's length holds".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub fn io(error: lsm::Error) -> StorageError {
    StorageError::Engine(match error {
        lsm::Error::Corrupt { what, detail } => lsm::Error::Io {
            file: what.to_owned(),
            detail,
        },
        other => other,
    })
}

/// docs/spec/storage/outbox.md, Batch
#[cold]
#[optimize(size)]
#[inline(never)]
fn unreplayed() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a read of a file of calls fails where batches the store replays may lie"
            .to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Left
#[cold]
#[optimize(size)]
#[inline(never)]
fn unrenewed() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a read of each file of calls fails, or of one beside a file of another format"
            .to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Left, Restored
#[cold]
#[optimize(size)]
#[inline(never)]
fn uncompacted() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a file of calls a read of which fails is left, so nothing compacts".to_owned(),
    })
}

/// docs/spec/storage/outbox.md, Frozen; docs/spec/storage/layout.md, Emptied
#[cold]
#[optimize(size)]
#[inline(never)]
fn reformatted() -> StorageError {
    StorageError::Layout(
        "the outbox is of another format, emptied with the store before 1.0".to_owned(),
    )
}

/// docs/spec/storage/end.md, Torn
#[cold]
#[optimize(size)]
#[inline(never)]
fn lost() -> StorageError {
    StorageError::Engine(lsm::Error::Corrupt {
        what: "journal",
        detail: "a frame of the outbox that does not read may hold a batch the store replays"
            .to_owned(),
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn indeterminate() -> StorageError {
    StorageError::CommitIndeterminate(Box::new(StorageError::Engine(lsm::Error::Indeterminate)))
}

/// docs/spec/storage/outbox.md, Key
#[cold]
#[optimize(size)]
#[inline(never)]
fn aborted(error: StorageError) -> StorageError {
    if error.code() == "EMBEDDED_STORAGE" {
        return error;
    }
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: format!("its open's rewrite failed: {error}"),
    })
}

/// docs/spec/storage/outbox.md, Batch
#[derive(Clone)]
pub enum Frame {
    /// docs/spec/storage/outbox.md, Coded
    Call {
        id: String,
        identity: String,
        body: Vec<u8>,
    },
    /// docs/spec/storage/outbox.md, Live
    Settled(String),
    /// docs/spec/storage/outbox.md, Renames
    Bound {
        identity: String,
        pairs: Vec<(String, String)>,
    },
    /// docs/spec/storage/outbox.md, Base
    Based {
        identity: String,
        named: usize,
        body: Vec<u8>,
    },
    /// docs/spec/storage/outbox.md, Kept
    Item(Vec<u8>),
    /// docs/spec/sync/auth/partitions.yaml, Clear
    Cleared(String),
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
#[derive(Clone, Default)]
pub struct Allocated {
    pub uploads: u32,
    pub schedules: Vec<crate::types::ScheduledJob>,
}

impl Allocated {
    /// docs/spec/mutations/scheduler.yaml, Once
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.schedules
            .iter()
            .map(|job| job.job_id.clone())
            .collect()
    }

    /// docs/spec/storage/outbox.md, Coded
    fn write(&self, out: &mut value::Writer) {
        out.u32(self.uploads);
        out.count(self.schedules.len());
        for job in &self.schedules {
            out.str(&job.job_id);
            out.u64(match job.kind {
                crate::types::ScheduledFunctionKind::Mutation => 0,
                crate::types::ScheduledFunctionKind::Action => 1,
            });
            out.str(&job.name);
            job.args.write(out);
            out.i64(job.due_time);
            out.i64(job.created_time);
        }
    }

    /// docs/spec/storage/outbox.md, Coded
    fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let uploads = input.u32()?;
        let schedules = (0..input.count()?)
            .map(|_| {
                let job_id = input.str()?;
                let kind = match input.tag(2)? {
                    0 => crate::types::ScheduledFunctionKind::Mutation,
                    _ => crate::types::ScheduledFunctionKind::Action,
                };
                let name = input.str()?;
                let args = Value::read(input)?;
                let due_time = input.i64()?;
                let created_time = input.i64()?;
                Ok(crate::types::ScheduledJob {
                    job_id,
                    kind,
                    name,
                    args,
                    due_time,
                    state: crate::types::ScheduledState::Pending,
                    created_time,
                    updated_time: created_time,
                    error: None,
                    call: None,
                })
            })
            .collect::<Result<_, value::Refusal>>()?;
        Ok(Self { uploads, schedules })
    }
}

/// docs/spec/storage/outbox.md, Coded
#[derive(Clone)]
pub struct Patch {
    pub key: String,
    pub unset: Vec<String>,
}

impl Frame {
    fn settled(frames: &[Self]) -> impl Iterator<Item = &str> {
        frames.iter().map_while(|frame| match frame {
            Self::Settled(id) => Some(id.as_str()),
            _ => None,
        })
    }

    pub(crate) const fn joined(&self) -> usize {
        match self {
            Self::Bound { pairs, .. } => pairs.len(),
            Self::Settled(_)
            | Self::Call { .. }
            | Self::Based { .. }
            | Self::Item(_)
            | Self::Cleared(_) => 0,
        }
    }

    pub(crate) fn unjoin(&mut self, joined: usize) {
        match self {
            Self::Bound { pairs, .. } => pairs.truncate(joined),
            Self::Settled(_)
            | Self::Call { .. }
            | Self::Based { .. }
            | Self::Item(_)
            | Self::Cleared(_) => {}
        }
    }

    /// docs/spec/storage/outbox.md, Coded
    #[cfg(feature = "counters")]
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's record is its parts, laid once"
    )]
    pub fn call(
        id: String,
        identity: String,
        path: &str,
        args: &Value,
        inserts: &[(String, String)],
        images: &[Image],
        receipt: Option<&Receipt>,
        claim: Claim,
    ) -> Self {
        let outcome = match receipt {
            Some(receipt) => Outcome::Answered(receipt.clone(), claim),
            None => Outcome::Run(claim),
        };
        let images: Vec<Cow<'_, Image>> = images.iter().map(Cow::Borrowed).collect();
        let inserts: Vec<(&str, &str)> = inserts
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        Self::patched(
            id,
            identity,
            path,
            args,
            &inserts,
            &images,
            &[],
            &[],
            &Allocated::default(),
            &Seals::default(),
            &outcome,
        )
    }

    /// docs/spec/storage/outbox.md, Coded
    #[expect(
        clippy::too_many_arguments,
        reason = "a call's record is its parts, laid once"
    )]
    pub fn patched(
        id: String,
        identity: String,
        path: &str,
        args: &Value,
        inserts: &[(&str, &str)],
        images: &[Cow<'_, Image>],
        patches: &[Option<Patch>],
        sealed: &[Sealed],
        allocated: &Allocated,
        seals: &Seals,
        outcome: &Outcome,
    ) -> Self {
        let body = coded(
            &id,
            &identity,
            path,
            args,
            inserts,
            (images, patches, sealed),
            (allocated, seals, outcome),
        );
        Self::Call { id, identity, body }
    }

    /// docs/spec/storage/outbox.md, Base
    pub fn based(identity: &str, table: &str, key: &str, value: &Value) -> Self {
        let (body, named) = based(identity, table, key, value);
        Self::Based {
            identity: identity.to_owned(),
            named,
            body,
        }
    }
}

/// docs/spec/storage/outbox.md, Base
fn based(identity: &str, table: &str, key: &str, value: &Value) -> (Vec<u8>, usize) {
    let write = |out: &mut value::Writer| {
        out.str(table);
        out.id(key);
        value.write(out);
    };
    let mut measured = value::Writer::measure();
    write(&mut measured);
    let named = measured.size();
    measured.u64(1);
    measured.str(identity);
    let mut out = value::Writer::with_capacity(measured.size());
    write(&mut out);
    out.u64(1);
    out.str(identity);
    (out.finish(), named)
}

/// docs/spec/storage/outbox.md, Base
fn partition<'a>(input: &mut value::Reader<'a>) -> Result<Option<&'a str>, value::Refusal> {
    Ok(match input.tag(2)? {
        0 => None,
        _ => Some(input.text()?),
    })
}

/// docs/spec/storage/outbox.md, Base
const UNNAMED: [u8; 1] = [0];

/// docs/spec/storage/outbox.md, Base
#[cfg(feature = "counters")]
pub static NAMING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/storage/outbox.md, Base
#[cfg(feature = "counters")]
fn naming() {
    NAMING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(feature = "counters"))]
const fn naming() {}

/// docs/spec/storage/outbox.md, Base
struct Based {
    identity: String,
    table: String,
    key: String,
    value: Value,
}

impl Based {
    /// docs/spec/storage/outbox.md, Base
    fn head(body: &[u8]) -> Result<(Option<&str>, &str, String), StorageError> {
        let mut input = value::Reader::new(body);
        let mut read = || -> Result<_, value::Refusal> {
            let table = input.text()?;
            let key = input.id()?;
            Value::skip(&mut input)?;
            let identity = partition(&mut input)?;
            input.finish()?;
            Ok((identity, table, key))
        };
        read().map_err(|_| unbased())
    }

    fn decode(body: &[u8], identity: &str) -> Result<Self, StorageError> {
        let mut input = value::Reader::new(body);
        let mut read = || -> Result<Self, value::Refusal> {
            let (table, key, value) = (input.str()?, input.id()?, Value::read(&mut input)?);
            let identity = partition(&mut input)?.unwrap_or(identity).to_owned();
            input.finish()?;
            Ok(Self {
                identity,
                table,
                key,
                value,
            })
        };
        read().map_err(|_| unbased())
    }

    fn body(&self) -> Vec<u8> {
        based(&self.identity, &self.table, &self.key, &self.value).0
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unbased() -> StorageError {
    unreadable("a coded base is not its partition, table, key and fields")
}

/// docs/spec/storage/outbox.md, Coded
fn minted(id: &str) -> Option<[u8; 16]> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let (pairs, []) = id.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let pairs: &[[u8; 2]; 16] = pairs.try_into().ok()?;
    let mut bytes = [0; 16];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(bytes)
}

/// docs/spec/storage/outbox.md, Coded
fn id_write(out: &mut value::Writer, id: &str) {
    if let Some(bytes) = minted(id) {
        out.u64(1);
        out.raw(&bytes);
    } else {
        out.u64(0);
        out.str(id);
    }
}

/// docs/spec/storage/outbox.md, Coded
fn id_read(input: &mut value::Reader<'_>) -> Result<String, value::Refusal> {
    Ok(match input.tag(2)? {
        0 => input.str()?,
        _ => value::Hex::encode(&input.array::<16>()?),
    })
}

/// docs/spec/storage/outbox.md, Coded, Args
fn coded(
    id: &str,
    identity: &str,
    path: &str,
    args: &Value,
    inserts: &[(&str, &str)],
    (images, patches, sealed): (&[Cow<'_, Image>], &[Option<Patch>], &[Sealed]),
    (allocated, seals, outcome): (&Allocated, &Seals, &Outcome),
) -> Vec<u8> {
    let write = |out: &mut value::Writer| {
        id_write(out, id);
        out.str(identity);
        out.str(path);
        args.write(out);
        out.count(inserts.len());
        for (table, row) in inserts {
            out.str(table);
            out.id(row);
        }
        out.count(images.len());
        for (at, image) in images.iter().enumerate() {
            match (&**image, patches.get(at).and_then(Option::as_ref)) {
                (Image::Deleted { table, row_id }, _) => {
                    out.u64(0);
                    out.str(table);
                    out.id(row_id);
                }
                (
                    Image::Value {
                        table,
                        row_id,
                        value,
                        creation_time,
                        ..
                    },
                    None,
                ) => {
                    out.u64(1);
                    out.str(table);
                    out.id(row_id);
                    out.f64(*creation_time);
                    value.write(out);
                }
                (
                    Image::Value {
                        table,
                        row_id,
                        value,
                        creation_time,
                        ..
                    },
                    Some(stands),
                ) => {
                    let keyed = stands.key != *row_id;
                    out.u64(if keyed { 2 } else { 3 });
                    out.str(table);
                    out.id(row_id);
                    out.f64(*creation_time);
                    if keyed {
                        out.id(&stands.key);
                    }
                    value.write(out);
                    out.count(stands.unset.len());
                    for field in &stands.unset {
                        out.str(field);
                    }
                }
            }
        }
        sealed_write(out, sealed);
        allocated.write(out);
        seals.write(out);
        outcome.write(out);
    };
    let mut measured = value::Writer::measure();
    write(&mut measured);
    let mut out = value::Writer::with_capacity(measured.size());
    write(&mut out);
    out.finish()
}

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
pub struct ItemRecord {
    out: value::Writer<'static>,
}

impl ItemRecord {
    #[must_use]
    pub fn new(identity: &str) -> Self {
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

    pub fn row(&mut self, table: &str, id: &str, created: f64, fields: &[u8]) {
        self.key(ROW, table, id);
        self.out.f64(created);
        self.out.bytes(fields);
    }

    pub fn gone(&mut self, table: &str, id: &str) {
        self.key(GONE, table, id);
    }

    /// docs/spec/mutations/revisions.yaml, Kept
    pub fn rejected(&mut self, id: &str, created: f64, fields: &[u8]) {
        self.key(REJECTED, "", id);
        self.out.f64(created);
        self.out.bytes(fields);
    }

    pub fn retracted(&mut self, id: &str) {
        self.key(RETRACTED, "", id);
    }

    /// docs/spec/mutations/scheduler.yaml, Ended
    pub fn job(&mut self, id: &str, fields: &[u8]) {
        self.key(JOB, crate::keyspace::schedules::SCHEDULED_FUNCTIONS, id);
        self.out.bytes(fields);
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub fn framed(&mut self, (room, author, turn): (&str, u64, u64), record: &[u8]) {
        self.key(FRAME, &framed_table(room), &framed_id(author, turn));
        self.out.bytes(&tagged(&mut |out| out.bytes(record)));
    }

    pub fn unframed(&mut self, (room, author, turn): (&str, u64, u64)) {
        self.key(UNFRAMED, &framed_table(room), &framed_id(author, turn));
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub fn pushed(&mut self, mutation_id: &str, frames: &[crate::room::Pushed]) {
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

    pub fn unpushed(&mut self, mutation_id: &str) {
        self.key(UNPUSHED, PUSHES, mutation_id);
    }

    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        self.out.finish()
    }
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
struct Item<'a> {
    table: String,
    id: String,
    kind: u8,
    created: f64,
    fields: &'a [u8],
}

impl<'a> Item<'a> {
    /// docs/spec/storage/outbox.md, Records
    fn read(unpacked: &'a [u8]) -> Result<(String, Vec<Self>), StorageError> {
        let shape = |_| unreadable("an item record is not its partition and its items");
        let mut input = value::Reader::new(unpacked);
        let identity = input.str().map_err(shape)?;
        let mut items = Vec::new();
        while !input.rest().is_empty() {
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
                JOB | FRAME | PUSHED => (0.0, input.slice().map_err(shape)?),
                _ => return Err(unreadable("an item of a kind this version does not hold")),
            };
            items.push(Self {
                table,
                id,
                kind,
                created,
                fields,
            });
        }
        Ok((identity, items))
    }

    /// docs/spec/storage/outbox.md, Kept
    fn keys(body: &[u8]) -> Result<Vec<Row>, StorageError> {
        let unpacked = unpacked(body)?;
        let (identity, items) = Item::read(&unpacked)?;
        Ok(items.iter().map(|item| item.key(&identity)).collect())
    }

    fn key(&self, identity: &str) -> Row {
        (identity.to_owned(), self.table.clone(), self.id.clone())
    }

    /// docs/spec/storage/outbox.md, Items
    fn payload(&self, identity: &str, out: &mut String) -> Result<(), StorageError> {
        let value = || -> Result<value::Object, StorageError> {
            let Ok(Value::Object(mut fields)) = Value::decode(self.fields) else {
                return Err(unreadable("an item's fields are not an object"));
            };
            fields.insert("_creationTime".to_owned(), Value::Float64(self.created));
            Ok(fields)
        };
        match self.kind {
            ROW => {
                let fields = value()?;
                row_payload(identity, &self.table, &self.id, out, &mut |out| {
                    json::write_object(&fields, out);
                });
            }
            REJECTED | JOB => {
                let (kind, fields) = if self.kind == JOB {
                    let Ok(Value::Object(fields)) = Value::decode(self.fields) else {
                        return Err(unreadable("an item's fields are not an object"));
                    };
                    ("job", fields)
                } else {
                    ("rejected", value()?)
                };
                valued_payload((kind, identity), &self.id, out, &mut |out| {
                    json::write_object(&fields, out);
                });
            }
            GONE => gone_payload(identity, &self.table, &self.id, out),
            FRAME | UNFRAMED => {
                let frame = framed_of(&self.table, &self.id)?;
                let record = (self.kind == FRAME).then_some(self.fields);
                framed_payload(identity, (&frame.0, frame.1, frame.2), record, out);
            }
            PUSHED => pushed_payload(identity, &self.id, Some(self.fields), out),
            UNPUSHED => pushed_payload(identity, &self.id, None, out),
            _ => retracted_payload(identity, &self.id, out),
        }
        Ok(())
    }
}

/// docs/spec/storage/outbox.md, Seals
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seals {
    /// docs/spec/sync/keys.yaml, Borne, Sender
    pub entries: Vec<SealEntry>,
    /// docs/spec/fields/sealed.yaml, Call
    pub secrets: Vec<Secret>,
    /// docs/spec/storage/outbox.md, Seals
    pub owed: Vec<crate::KeyringOwed>,
}

/// docs/spec/sync/keys.yaml, Borne, Sender
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealEntry {
    pub root: [u8; 32],
    pub bytes: Vec<u8>,
}

/// docs/spec/storage/outbox.md, Seals
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    pub root: [u8; 32],
    pub key: [u8; 16],
    /// docs/spec/storage/outbox.md, Seals
    pub wrapped: Vec<u8>,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secret")
            .field("root", &self.root)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Seals {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.secrets.is_empty() && self.owed.is_empty()
    }

    pub(crate) fn write(&self, out: &mut value::Writer) {
        out.count(self.entries.len());
        for entry in &self.entries {
            out.raw(&entry.root);
            out.bytes(&entry.bytes);
        }
        out.count(self.secrets.len());
        for secret in &self.secrets {
            out.raw(&secret.root);
            out.raw(&secret.key);
            out.bytes(&secret.wrapped);
        }
        out.count(self.owed.len());
        for owed in &self.owed {
            out.str(&owed.table);
            out.str(&owed.row);
            out.str(&owed.user);
            out.bool(owed.verified);
            out.str(&owed.members);
            out.str(&owed.member);
            out.u64(owed.at);
        }
    }

    pub(crate) fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let count = input.count()?;
        let mut entries = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            entries.push(SealEntry {
                root: input.array()?,
                bytes: input.bytes()?,
            });
        }
        let count = input.count()?;
        let mut secrets = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            secrets.push(Secret {
                root: input.array()?,
                key: input.array()?,
                wrapped: input.bytes()?,
            });
        }
        let count = input.count()?;
        let mut owed = Vec::with_capacity(count.min(input.rest().len()));
        for _ in 0..count {
            owed.push(crate::KeyringOwed {
                table: input.str()?,
                row: input.str()?,
                user: input.str()?,
                verified: input.bool()?,
                removed: true,
                members: input.str()?,
                member: input.str()?,
                at: input.u64()?,
                push: 0,
                settled: false,
            });
        }
        Ok(Self {
            entries,
            secrets,
            owed,
        })
    }
}

/// docs/spec/storage/outbox.md, Coded
struct Called {
    id: String,
    identity: String,
    path: String,
    args: Value,
    inserts: Vec<(String, String)>,
    images: Vec<Image>,
    patches: Vec<Option<Patch>>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
    sealed: Vec<Sealed>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    allocated: Allocated,
    /// docs/spec/storage/outbox.md, Seals
    seals: Seals,
    outcome: Outcome,
}

impl Called {
    /// docs/spec/storage/outbox.md, Coded
    fn head(body: &[u8]) -> Result<(String, &str), StorageError> {
        let mut input = value::Reader::new(body);
        let id = id_read(&mut input).map_err(|_| uncoded())?;
        let identity = input.text().map_err(|_| uncoded())?;
        Ok((id, identity))
    }

    /// docs/spec/storage/outbox.md, Coded, Images, Named
    fn stands(&self) -> (Vec<(String, String)>, Stance) {
        let stands = self
            .images
            .iter()
            .zip(&self.patches)
            .filter_map(|(image, patch)| match (image, patch) {
                (Image::Value { table, .. }, Some(patch)) => {
                    Some((table.clone(), patch.key.clone()))
                }
                _ => None,
            })
            .collect();
        let stance = match self.outcome {
            Outcome::Gated { .. } => Stance::Gated,
            Outcome::Parked(_) | Outcome::Refused { .. } => Stance::Parked,
            _ => Stance::Named,
        };
        (stands, stance)
    }

    fn decode(body: &[u8]) -> Result<Self, StorageError> {
        Self::read(&mut value::Reader::new(body)).map_err(|_| uncoded())
    }

    fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let (id, identity, path) = (id_read(input)?, input.str()?, input.str()?);
        let args = Value::read(input)?;
        let inserts = (0..input.count()?)
            .map(|_| Ok((input.str()?, input.id()?)))
            .collect::<Result<_, value::Refusal>>()?;
        let count = input.count()?;
        let mut images = Vec::with_capacity(count.min(input.rest().len()));
        let mut patches = Vec::new();
        for at in 0..count {
            let kind = input.tag(4)?;
            let (table, row_id) = (input.str()?, input.id()?);
            if kind == 0 {
                images.push(Image::Deleted { table, row_id });
                continue;
            }
            let creation_time = input.f64()?;
            let key = match kind {
                2 => Some(input.id()?),
                3 => Some(row_id.clone()),
                _ => None,
            };
            images.push(Image::Value {
                table,
                row_id,
                value: Value::read(input)?,
                collaborative: Vec::new(),
                creation_time,
            });
            if let Some(key) = key {
                let unset = (0..input.count()?)
                    .map(|_| input.str())
                    .collect::<Result<_, value::Refusal>>()?;
                patches.resize(at, None);
                patches.push(Some(Patch { key, unset }));
            }
        }
        let sealed = sealed_read(input)?;
        let allocated = Allocated::read(input)?;
        let seals = Seals::read(input)?;
        let outcome = match input.tag(9)? {
            0 => Outcome::Run(Claim::read(input)?),
            1 => {
                let claim = Claim::read(input)?;
                Outcome::Answered(
                    Receipt {
                        owner: input.str()?,
                        mutation: input.str()?,
                        result: Value::read(input)?,
                    },
                    claim,
                )
            }
            4 => Outcome::Parked(None),
            5 => Outcome::Parked(Some((input.str()?, input.str()?))),
            tag @ (6 | 7) => Outcome::Gated {
                receipt: if tag == 7 {
                    Some((input.str()?, input.str()?))
                } else {
                    None
                },
                account: input.option(&mut |input| Ok((input.str()?, input.str()?)))?,
            },
            8 => Outcome::Refused {
                code: input.str()?,
                failure: Value::read(input)?,
            },
            kept => Outcome::Forwarded(Forward {
                replica: crate::Replica {
                    id: input.array()?,
                    key: input.option(&mut |input| input.array())?,
                },
                receipt: if kept == 3 {
                    Some((input.str()?, input.str()?))
                } else {
                    None
                },
            }),
        };
        input.finish()?;
        Ok(Self {
            id,
            identity,
            path,
            args,
            inserts,
            images,
            patches,
            sealed,
            allocated,
            seals,
            outcome,
        })
    }

    fn body(&self) -> Vec<u8> {
        let inserts: Vec<(&str, &str)> = self
            .inserts
            .iter()
            .map(|(table, row)| (table.as_str(), row.as_str()))
            .collect();
        let images: Vec<Cow<'_, Image>> = self.images.iter().map(Cow::Borrowed).collect();
        coded(
            &self.id,
            &self.identity,
            &self.path,
            &self.args,
            &inserts,
            (&images, &self.patches, &self.sealed),
            (&self.allocated, &self.seals, &self.outcome),
        )
    }

    /// docs/spec/storage/outbox.md, Rot
    fn whole(
        &mut self,
        base: &mut dyn FnMut(usize) -> Result<Option<Object>, StorageError>,
    ) -> Result<(), StorageError> {
        let patches = std::mem::take(&mut self.patches);
        let mut lost = Vec::new();
        let mut nth = 0;
        for (at, patch) in patches.into_iter().enumerate() {
            let (Some(patch), Some(Image::Value { value, .. })) = (patch, self.images.get_mut(at))
            else {
                continue;
            };
            nth += 1;
            let Some(mut whole) = base(nth - 1)? else {
                lost.push(at);
                continue;
            };
            for field in &patch.unset {
                whole.remove(field);
            }
            let Value::Object(set) = std::mem::replace(value, Value::Null) else {
                return Err(uncoded());
            };
            for (field, set) in set {
                whole.insert(field, set);
            }
            *value = Value::Object(whole);
        }
        for &at in lost.iter().rev() {
            self.images.remove(at);
        }
        // docs/spec/storage/outbox.md, Coded, Rot
        self.sealed.retain_mut(|sealed| {
            if lost.binary_search(&sealed.image).is_ok() {
                return false;
            }
            sealed.image -= lost.partition_point(|&at| at < sealed.image);
            true
        });
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Renames
    fn rename(&mut self, names: &FxHashMap<String, String>) -> bool {
        if names.is_empty() {
            return false;
        }
        let mut reached = renamed(&mut self.args, names);
        for (_, row) in &mut self.inserts {
            reached |= renamed_id(row, names);
        }
        for image in &mut self.images {
            let (Image::Value { row_id, .. } | Image::Deleted { row_id, .. }) = image;
            reached |= renamed_id(row_id, names);
            if let Image::Value { value, .. } = image {
                reached |= renamed(value, names);
            }
        }
        for job in &mut self.allocated.schedules {
            reached |= renamed(&mut job.args, names);
        }
        if let Outcome::Answered(receipt, _) = &mut self.outcome {
            reached |= renamed(&mut receipt.result, names);
        }
        reached
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncoded() -> StorageError {
    unreadable(
        "a coded call is not its id, partition, path, arguments, inserts, images and receipt",
    )
}

/// docs/spec/storage/outbox.md, Records
enum Record<'a> {
    Plain(Plain<'a>),
    /// docs/spec/storage/outbox.md, Coded
    Coded {
        id: String,
        identity: &'a str,
        body: &'a [u8],
    },
    /// docs/spec/storage/outbox.md, Base
    Based {
        identity: &'a str,
        table: &'a str,
        key: String,
    },
    Store([u8; 16]),
    Batch {
        sequence: u64,
        synced: u64,
        ops: &'a [u8],
    },
    /// docs/spec/storage/outbox.md, Kept
    Items(Vec<Row>),
}

/// docs/spec/storage/outbox.md, Records, Incompatible
fn records(payload: &[u8]) -> Result<Vec<(Record<'_>, usize, usize)>, StorageError> {
    let mut out: Vec<(Record<'_>, usize, usize)> = Vec::new();
    let mut unnamed: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        let Some(&[kind, a, b, c, d]) = payload.get(at..at + RECORD) else {
            return Err(unreadable("a record's head is cut short"));
        };
        let size = u32::from_be_bytes([a, b, c, d]) as usize;
        let from = at + RECORD;
        let body = payload
            .get(from..from.saturating_add(size))
            .ok_or_else(|| unreadable("a record is cut short"))?;
        at = from + size;
        let record = match kind {
            SETTLED..=KEPT => {
                let plain = Plain::decode(body)?;
                if plain.kind() != kind {
                    return Err(unreadable("a record's body is of another kind"));
                }
                Record::Plain(plain)
            }
            CODED => {
                let (id, identity) = Called::head(body)?;
                // docs/spec/storage/outbox.md, Base
                for base in std::mem::take(&mut unnamed) {
                    naming();
                    if let Some((
                        Record::Based {
                            identity: named, ..
                        },
                        ..,
                    )) = out.get_mut(base)
                    {
                        *named = identity;
                    }
                }
                Record::Coded { id, identity, body }
            }
            BASED => {
                let (identity, table, key) = Based::head(body)?;
                if identity.is_none() {
                    unnamed.push(out.len());
                }
                Record::Based {
                    identity: identity.unwrap_or_default(),
                    table,
                    key,
                }
            }
            ITEM => Record::Items(Item::keys(body)?),
            STORE => Record::Store(
                body.try_into()
                    .map_err(|_| unreadable("a store record is not 16 bytes"))?,
            ),
            BATCH => {
                let (sequence, rest) = body
                    .split_first_chunk::<8>()
                    .ok_or_else(|| unreadable("a batch lacks its marks"))?;
                let (synced, ops) = rest
                    .split_first_chunk::<8>()
                    .ok_or_else(|| unreadable("a batch lacks its marks"))?;
                Record::Batch {
                    sequence: u64::from_be_bytes(*sequence),
                    synced: u64::from_be_bytes(*synced),
                    ops,
                }
            }
            kind if kind >= PRIVATE => continue,
            _ => return Err(unreadable("a record of a kind this version does not hold")),
        };
        out.push((record, from, size));
    }
    if !unnamed.is_empty() {
        return Err(unbased());
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Spot {
    at: u64,
    length: u64,
    from: usize,
    size: usize,
    weight: u64,
}

/// docs/spec/runtime/tabs.yaml, Receipt
#[derive(Clone)]
pub struct Receipt {
    pub(crate) owner: String,
    pub(crate) mutation: String,
    pub(crate) result: Value,
}

pub(crate) type Row = (String, String, String);

#[derive(Clone)]
pub struct Run {
    identity: String,
    pub at: u64,
    pub length: u64,
}

/// docs/spec/storage/outbox.md, Shelved
#[derive(Clone, Default)]
pub struct Kept {
    pub file: usize,
    pub runs: Vec<Run>,
}

impl Kept {
    /// docs/spec/storage/outbox.md, Compact
    const fn names(&self, file: usize) -> bool {
        file == self.file && !self.runs.is_empty()
    }

    const fn any(&self) -> bool {
        !self.runs.is_empty()
    }
}

fn runs_payload(runs: &[Run], out: &mut String) {
    out.push('[');
    for (index, run) in runs.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        json::write_text(&run.identity, out);
        out.push(',');
        out.push_str(&run.at.to_string());
        out.push(',');
        out.push_str(&run.length.to_string());
        out.push(']');
    }
    out.push(']');
}

fn runs_decode(raw: &str) -> Result<Vec<Run>, StorageError> {
    json::array(raw)?
        .into_iter()
        .map(|run| {
            let parts = json::array(run.get())?;
            let [identity, at, length] = parts.as_slice() else {
                return Err(unreadable("a run is not [identity, at, length]"));
            };
            Ok(Run {
                identity: string(identity.get())?,
                at: number(at.get())?,
                length: number(length.get())?,
            })
        })
        .collect()
}

/// docs/spec/storage/outbox.md, Records
enum Plain<'a> {
    Settled(Cow<'a, [String]>),
    Bound {
        identity: Cow<'a, str>,
        pairs: Cow<'a, [(String, String)]>,
    },
    Kept(Cow<'a, Kept>),
}

impl Plain<'_> {
    const fn kind(&self) -> u8 {
        match self {
            Self::Settled(_) => SETTLED,
            Self::Bound { .. } => BOUND,
            Self::Kept(_) => KEPT,
        }
    }

    fn payload(&self, out: &mut String) {
        match self {
            Self::Settled(ids) => settled_payload(&mut ids.iter().map(String::as_str), out),
            Self::Bound {
                identity,
                pairs: bound,
            } => {
                out.push_str("{\"bound\":");
                pairs(bound, out);
                out.push_str(",\"identity\":");
                json::write_text(identity, out);
                out.push('}');
            }
            Self::Kept(kept) => {
                out.push_str("{\"kept\":");
                runs_payload(&kept.runs, out);
                out.push_str(",\"in\":");
                out.push(if kept.file == 0 { '0' } else { '1' });
                out.push('}');
            }
        }
    }
}

fn settled_payload(ids: &mut dyn Iterator<Item = &str>, out: &mut String) {
    out.push_str("{\"settled\":[");
    for (index, id) in ids.enumerate() {
        if index > 0 {
            out.push(',');
        }
        json::write_text(id, out);
    }
    out.push_str("]}");
}

impl Plain<'_> {
    fn decode(payload: &[u8]) -> Result<Plain<'_>, StorageError> {
        let text = std::str::from_utf8(payload).map_err(|_| unreadable("a frame is not UTF-8"))?;
        let fields = json::object(text).map_err(|_| unreadable("a frame is not a JSON object"))?;
        let field = |name: &str| fields.get(name).copied().map(json::Raw::get);
        let required = |name: &str| field(name).ok_or_else(|| unreadable("a frame lacks a field"));
        if let Some(ids) = field("settled") {
            let json::Json::Array(items) = json::read(ids)? else {
                return Err(unreadable("a settled frame names no list"));
            };
            return items
                .into_iter()
                .map(|item| match item {
                    json::Json::String(id) => Ok(id),
                    _ => Err(unreadable("a settled id is not a string")),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(|ids| Plain::Settled(Cow::Owned(ids)));
        }
        if let Some(bound) = field("bound") {
            return Ok(Plain::Bound {
                identity: Cow::Owned(string(required("identity")?)?),
                pairs: Cow::Owned(pairs_decode(bound)?),
            });
        }
        if let Some(runs) = field("kept") {
            let file = match required("in")? {
                "0" => 0,
                "1" => 1,
                _ => return Err(unreadable("a kept index names no kept file")),
            };
            return Ok(Plain::Kept(Cow::Owned(Kept {
                file,
                runs: runs_decode(runs)?,
            })));
        }
        Err(unreadable("a frame of a kind this version does not hold"))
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
}

/// docs/spec/storage/outbox.md, Items
fn kept_bytes(
    rest: &[&json::Raw],
    held: bool,
    whole: bool,
) -> Result<Option<Vec<u8>>, StorageError> {
    match rest {
        [bytes] if held => Ok(Some(if whole { bytes_of(bytes)? } else { Vec::new() })),
        [] if !held => Ok(None),
        _ => Err(unreadable("a kept frame holds the wrong parts")),
    }
}

/// docs/spec/storage/outbox.md, Items
fn framed_decode(frame: &str, held: bool, whole: bool) -> Result<Keep, StorageError> {
    let shape = || unreadable("a kept frame is not [room, author, turn, record]");
    let parts = json::array(frame)?;
    let ([room, author, turn], record) = parts.split_first_chunk().ok_or_else(shape)?;
    Ok(Keep::Framed {
        table: framed_table(&string(room.get())?),
        id: framed_id(number(author.get())?, number(turn.get())?),
        record: kept_bytes(record, held, whole)?,
    })
}

/// docs/spec/storage/outbox.md, Items
fn pushed_decode(pushed: &str, held: bool, whole: bool) -> Result<Keep, StorageError> {
    let shape = || unreadable("a kept push is not [mutation, rooms]");
    let parts = json::array(pushed)?;
    let ([id], rooms) = parts.split_first_chunk().ok_or_else(shape)?;
    Ok(Keep::Pushed {
        id: string(id.get())?,
        rooms: kept_bytes(rooms, held, whole)?,
    })
}

/// docs/spec/storage/outbox.md, Items
fn held(value: &str, whole: bool) -> Result<Value, StorageError> {
    if !whole {
        return Ok(Value::Null);
    }
    match json::value(value)? {
        object @ Value::Object(_) => Ok(object),
        _ => Err(unreadable("a kept item's value is not an object")),
    }
}

impl Keep {
    /// docs/spec/storage/outbox.md, Damaged
    pub fn decode(payload: &[u8], identity: &str, whole: bool) -> Result<Self, StorageError> {
        let text = std::str::from_utf8(payload).map_err(|_| unreadable("an item is not UTF-8"))?;
        let fields = json::object(text).map_err(|_| unreadable("an item is not a JSON object"))?;
        let field = |name: &str| fields.get(name).copied().map(json::Raw::get);
        let required = |name: &str| field(name).ok_or_else(|| unreadable("an item lacks a field"));
        if string(required("identity")?)? != identity {
            return Err(unreadable("an item of another partition"));
        }
        if let Some(row) = field("row") {
            let parts = json::array(row)?;
            let [table, id, value] = parts.as_slice() else {
                return Err(unreadable("a kept row is not [table, row, value]"));
            };
            return Ok(Self::Row {
                table: string(table.get())?,
                id: string(id.get())?,
                value: held(value.get(), whole)?,
            });
        }
        if let Some(gone) = field("gone") {
            let parts = json::array(gone)?;
            let [table, id] = parts.as_slice() else {
                return Err(unreadable("a gone item is not [table, row]"));
            };
            return Ok(Self::Gone {
                table: string(table.get())?,
                id: string(id.get())?,
            });
        }
        if let Some(rejected) = field("rejected") {
            let parts = json::array(rejected)?;
            let [id, value] = parts.as_slice() else {
                return Err(unreadable("a rejected item is not [revision, value]"));
            };
            return Ok(Self::Rejected {
                id: string(id.get())?,
                value: held(value.get(), whole)?,
            });
        }
        if let Some(id) = field("retracted") {
            return Ok(Self::Retracted { id: string(id)? });
        }
        for (name, held) in [("frame", true), ("unframed", false)] {
            if let Some(frame) = field(name) {
                return framed_decode(frame, held, whole);
            }
        }
        for (name, held) in [("pushed", true), ("unpushed", false)] {
            if let Some(pushed) = field(name) {
                return pushed_decode(pushed, held, whole);
            }
        }
        if let Some(job) = field("job") {
            let parts = json::array(job)?;
            let [id, value] = parts.as_slice() else {
                return Err(unreadable("a kept job is not [job, value]"));
            };
            return Ok(Self::Job {
                id: string(id.get())?,
                value: held(value.get(), whole)?,
            });
        }
        if let Some(pair) = field("pair") {
            let parts = json::array(pair)?;
            let [table, from, to] = parts.as_slice() else {
                return Err(unreadable("a kept pair is not [table, from, to]"));
            };
            return Ok(Self::Pair {
                table: string(table.get())?,
                from: string(from.get())?,
                to: string(to.get())?,
            });
        }
        if let Some(id) = field("file") {
            let shape = || unreadable("a kept file's meta is not [type, url, created]");
            let parts = json::array(required("meta")?)?;
            let [content_type, url, created] = parts.as_slice() else {
                return Err(shape());
            };
            let text = |raw: &json::Raw| match json::read(raw.get())? {
                json::Json::String(text) => Ok(Some(text)),
                json::Json::Null => Ok(None),
                _ => Err(shape()),
            };
            let json::Json::Number(created) = json::read(created.get())? else {
                return Err(shape());
            };
            return Ok(Self::File {
                id: string(id)?,
                content_type: text(content_type)?,
                url: text(url)?,
                created: created.as_i64().ok_or_else(shape)?,
                size: number(required("size")?)?,
            });
        }
        Err(unreadable("an item of a kind this version does not hold"))
    }
}

fn zero(file: &dyn lsm::File, at: u64, length: u64) -> Result<(), lsm::Error> {
    let zeros = vec![0; usize::try_from(length).unwrap_or(PIECE).min(PIECE)];
    let mut done = 0;
    while done < length {
        let take = usize::try_from(length - done).unwrap_or(PIECE).min(PIECE);
        file.write(at + done, &zeros[..take])?;
        done += take as u64;
    }
    Ok(())
}

fn pair_payload(identity: &str, table: &str, from: &str, to: &str, out: &mut String) {
    out.push_str("{\"pair\":[");
    json::write_text(table, out);
    out.push(',');
    json::write_text(from, out);
    out.push(',');
    json::write_text(to, out);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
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
            Self::File { .. } | Self::Pair { .. } => None,
        }
    }
}

/// docs/spec/storage/outbox.md, Items
pub fn gone_payload(identity: &str, table: &str, id: &str, out: &mut String) {
    out.push_str("{\"gone\":[");
    json::write_text(table, out);
    out.push(',');
    json::write_text(id, out);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

/// docs/spec/storage/outbox.md, Items
fn framed_payload(
    identity: &str,
    (room, author, turn): (&str, u64, u64),
    record: Option<&[u8]>,
    out: &mut String,
) {
    out.push_str(if record.is_some() {
        "{\"frame\":["
    } else {
        "{\"unframed\":["
    });
    json::write_text(room, out);
    out.push(',');
    out.push_str(&author.to_string());
    out.push(',');
    out.push_str(&turn.to_string());
    if let Some(record) = record {
        out.push(',');
        json::write(&Value::Bytes(record.to_vec()), out);
    }
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

/// docs/spec/storage/outbox.md, Items
fn pushed_payload(identity: &str, mutation_id: &str, rooms: Option<&[u8]>, out: &mut String) {
    out.push_str(if rooms.is_some() {
        "{\"pushed\":["
    } else {
        "{\"unpushed\":["
    });
    json::write_text(mutation_id, out);
    if let Some(rooms) = rooms {
        out.push(',');
        json::write(&Value::Bytes(rooms.to_vec()), out);
    }
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

/// docs/spec/storage/outbox.md, Items
fn bytes_of(raw: &json::Raw) -> Result<Vec<u8>, StorageError> {
    match json::value(raw.get())? {
        Value::Bytes(bytes) => Ok(bytes),
        _ => Err(unreadable("a kept frame's bytes are not bytes")),
    }
}

/// docs/spec/storage/outbox.md, Items
pub fn valued_payload(
    (kind, identity): (&str, &str),
    id: &str,
    out: &mut String,
    value: &mut dyn FnMut(&mut String),
) {
    out.push_str("{\"");
    out.push_str(kind);
    out.push_str("\":[");
    json::write_text(id, out);
    out.push(',');
    value(out);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

/// docs/spec/storage/outbox.md, Items
pub fn retracted_payload(identity: &str, id: &str, out: &mut String) {
    out.push_str("{\"retracted\":");
    json::write_text(id, out);
    out.push_str(",\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

pub fn row_payload(
    identity: &str,
    table: &str,
    id: &str,
    out: &mut String,
    value: &mut dyn FnMut(&mut String),
) {
    out.push_str("{\"row\":[");
    json::write_text(table, out);
    out.push(',');
    json::write_text(id, out);
    out.push(',');
    value(out);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

pub struct Filed<'a> {
    pub id: &'a str,
    pub content_type: Option<&'a str>,
    pub url: Option<&'a str>,
    pub created: i64,
    pub size: u64,
}

impl Filed<'_> {
    fn payload(&self, identity: &str, out: &mut String) {
        out.push_str("{\"file\":");
        json::write_text(self.id, out);
        out.push_str(",\"identity\":");
        json::write_text(identity, out);
        out.push_str(",\"meta\":[");
        optional(self.content_type, out);
        out.push(',');
        optional(self.url, out);
        out.push(',');
        out.push_str(&self.created.to_string());
        out.push_str("],\"size\":");
        out.push_str(&self.size.to_string());
        out.push('}');
    }
}

fn optional(text: Option<&str>, out: &mut String) {
    match text {
        Some(text) => json::write_text(text, out),
        None => out.push_str("null"),
    }
}

fn pairs(pairs: &[(String, String)], out: &mut String) {
    out.push('[');
    for (index, (first, second)) in pairs.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        json::write_text(first, out);
        out.push(',');
        json::write_text(second, out);
        out.push(']');
    }
    out.push(']');
}

fn string(raw: &str) -> Result<String, StorageError> {
    match json::read(raw)? {
        json::Json::String(text) => Ok(text),
        _ => Err(unreadable("a field is not a string")),
    }
}

fn number(raw: &str) -> Result<u64, StorageError> {
    raw.parse()
        .map_err(|_| unreadable("a field is not a whole number"))
}

fn pairs_decode(raw: &str) -> Result<Vec<(String, String)>, StorageError> {
    let json::Json::Array(items) = json::read(raw)? else {
        return Err(unreadable("a list of pairs is not a list"));
    };
    items
        .into_iter()
        .map(|item| match item {
            json::Json::Array(pair) => match <[json::Json; 2]>::try_from(pair) {
                Ok([json::Json::String(first), json::Json::String(second)]) => Ok((first, second)),
                _ => Err(unreadable("a pair is not two strings")),
            },
            _ => Err(unreadable("a pair is not a list")),
        })
        .collect()
}

pub struct Header {
    epoch: u64,
    pub region: u64,
    pub sum: u32,
    /// docs/spec/storage/outbox.md, Left
    left: bool,
    shut: Shut,
    id: [u8; 16],
    /// docs/spec/storage/outbox.md, Current
    bytes: [u8; SHUT_HEADER],
}

impl Header {
    /// docs/spec/storage/outbox.md, Version
    fn new(
        cipher: &Cipher,
        id: [u8; 16],
        epoch: u64,
        (region, sum): (u64, u32),
        left: bool,
        shut: Shut,
    ) -> Self {
        let mut bytes = [0u8; SHUT_HEADER];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8] = VERSION;
        bytes[9] = u8::from(left);
        if let Shut::Closed { end } = shut {
            bytes[10] = 1;
            bytes[SEALED_HEADER..].copy_from_slice(&end.to_be_bytes());
        }
        bytes[12..20].copy_from_slice(&epoch.to_be_bytes());
        bytes[20..28].copy_from_slice(&region.to_be_bytes());
        bytes[28..32].copy_from_slice(&sum.to_be_bytes());
        let own = checksum(&bytes[..32]);
        bytes[32..HEADER].copy_from_slice(&own.to_be_bytes());
        bytes[HEADER..HEADER + 16].copy_from_slice(&id);
        let nonce = cipher.nonce();
        bytes[HEADER + 16..HEADER + 16 + NONCE].copy_from_slice(&nonce);
        let tag = cipher.seal(&Self::data(&id, &bytes), &nonce, &mut []);
        bytes[HEADER + 16 + NONCE..SEALED_HEADER].copy_from_slice(&tag);
        Self {
            epoch,
            region,
            sum,
            left,
            shut,
            id,
            bytes,
        }
    }

    fn data(id: &[u8; 16], bytes: &[u8]) -> Data {
        Data::new(
            Kind::Outbox,
            id,
            &[&[0], &bytes[8..HEADER], &bytes[SEALED_HEADER..SHUT_HEADER]],
        )
    }

    fn write(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let bytes = &self.bytes;
        file.write(0, bytes)?;
        file.write(COPY as u64, bytes)
    }

    /// docs/spec/storage/outbox.md, Current; docs/spec/storage/lifecycle.yaml, Shut
    fn lay(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let bytes = &self.bytes;
        file.write(0, bytes)?;
        file.order()?;
        file.write(COPY as u64, bytes)?;
        file.order()
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    fn twin(&self, file: &dyn lsm::File) -> bool {
        let bytes = &self.bytes;
        [0, COPY as u64].iter().all(|&at| {
            let mut head = [0; SHUT_HEADER];
            let head = &mut head[..bytes.len()];
            file.read(at, head).is_ok_and(|read| read == bytes.len()) && head == bytes
        })
    }

    /// docs/spec/storage/outbox.md, Compact
    fn whole(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let header = &self.bytes;
        let mut bytes = vec![0; COPY + header.len()];
        bytes[..header.len()].copy_from_slice(header);
        bytes[COPY..].copy_from_slice(header);
        file.write(0, &bytes)
    }

    /// docs/spec/storage/outbox.md, Current
    pub fn read(file: &dyn lsm::File, cipher: &Cipher) -> Result<Headed, StorageError> {
        let mut unread = false;
        let mut other = false;
        let mut holds = None;
        for (at, holding) in [(0, Held::First), (COPY as u64, Held::Second)] {
            let mut head = [0; SHUT_HEADER];
            match file.read(at, &mut head) {
                Ok(read) => match Self::decode(&head[..read], cipher)? {
                    Decoded::Holds(header) => {
                        if holds.is_none() {
                            holds = Some(Headed::Holds(header, holding));
                        }
                    }
                    Decoded::Other => other = true,
                    Decoded::Absent => {}
                },
                Err(_) => unread = true,
            }
        }
        // docs/spec/storage/outbox.md, Version
        Ok(if other {
            Headed::Other
        } else if let Some(holds) = holds {
            holds
        } else if unread {
            Headed::Unread
        } else {
            Headed::Absent
        })
    }

    /// docs/spec/storage/outbox.md, Key, Version
    fn decode(bytes: &[u8], cipher: &Cipher) -> Result<Decoded, StorageError> {
        let Some(head) = bytes.get(..HEADER) else {
            return Ok(Decoded::Absent);
        };
        let word =
            |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let long = |at: usize| (u64::from(word(at)) << 32) | u64::from(word(at + 4));
        if &head[..8] != MAGIC || checksum(&head[..32]) != word(32) {
            return Ok(Decoded::Absent);
        }
        // docs/spec/storage/outbox.md, Frozen
        if head[8] != VERSION {
            return Ok(Decoded::Other);
        }
        if head[9] > 1 || head[10] > 1 || head[11] != 0 {
            return Err(unreadable("a header's flags are not its format's"));
        }
        let Some(sealed) = bytes.get(..SHUT_HEADER) else {
            return Ok(Decoded::Absent);
        };
        let mut copy = [0u8; SHUT_HEADER];
        copy.copy_from_slice(sealed);
        let mut id = [0u8; 16];
        id.copy_from_slice(&sealed[HEADER..HEADER + 16]);
        let mut nonce = [0u8; NONCE];
        nonce.copy_from_slice(&sealed[HEADER + 16..HEADER + 16 + NONCE]);
        if !cipher.open(
            &Self::data(&id, sealed),
            &nonce,
            &mut [],
            &sealed[HEADER + 16 + NONCE..SEALED_HEADER],
        ) {
            return Ok(Decoded::Absent);
        }
        let shut = if head[10] == 1 {
            let mut end = [0u8; 8];
            end.copy_from_slice(&sealed[SEALED_HEADER..SHUT_HEADER]);
            Shut::Closed {
                end: u64::from_be_bytes(end),
            }
        } else {
            Shut::Open
        };
        Ok(Decoded::Holds(Self {
            epoch: long(12),
            region: long(20),
            sum: word(28),
            left: head[9] == 1,
            shut,
            id,
            bytes: copy,
        }))
    }
}

/// docs/spec/storage/outbox.md, Current
pub enum Headed {
    Holds(Header, Held),
    Absent,
    Unread,
    /// docs/spec/storage/outbox.md, Frozen
    Other,
}

/// docs/spec/storage/outbox.md, Version
enum Decoded {
    Holds(Header),
    Absent,
    Other,
}

/// docs/spec/storage/outbox.md, Rewritten
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Held {
    First,
    Second,
}

#[cfg(feature = "counters")]
impl Headed {
    pub fn header(self) -> Option<Header> {
        match self {
            Self::Holds(header, _) => Some(header),
            Self::Absent | Self::Unread | Self::Other => None,
        }
    }
}

pub struct Reader {
    file: Arc<dyn lsm::File>,
    form: Seal,
    buffer: Vec<u8>,
    from: u64,
    start: usize,
    limit: u64,
    opened: u64,
    /// docs/spec/storage/outbox.md, Current
    scanning: bool,
    narrow: bool,
    unread: bool,
    /// docs/spec/storage/outbox.md, Version
    sum: Option<lsm::Accumulator>,
    summing: u64,
}

impl Reader {
    pub fn new(file: Arc<dyn lsm::File>, form: Seal, at: u64, limit: u64) -> Self {
        Self {
            file,
            form,
            buffer: Vec::new(),
            from: at,
            start: 0,
            limit,
            opened: 0,
            scanning: false,
            narrow: false,
            unread: false,
            sum: None,
            summing: 0,
        }
    }

    fn at(&self) -> u64 {
        self.from + self.start as u64
    }

    fn seek(&mut self, at: u64, limit: u64) {
        self.limit = limit;
        let end = self.from + self.buffer.len() as u64;
        if (self.from..=end).contains(&at) && at >= self.opened {
            self.start = usize::try_from(at - self.from).unwrap_or(usize::MAX);
        } else {
            self.buffer.clear();
            self.from = at;
            self.start = 0;
            self.opened = 0;
        }
    }

    fn fill(&mut self, need: usize) -> Result<bool, StorageError> {
        if self.buffer.len() - self.start >= need {
            return Ok(true);
        }
        let at = self.at();
        if at.saturating_add(need as u64) > self.limit {
            return Ok(false);
        }
        self.buffer.drain(..self.start);
        self.from = at;
        self.start = 0;
        let left = usize::try_from(self.limit - at).unwrap_or(usize::MAX);
        let held = self.buffer.len();
        let window = if self.narrow { need } else { need.max(PIECE) };
        self.buffer.resize(window.min(left), 0);
        let read = match self.file.read(at + held as u64, &mut self.buffer[held..]) {
            Ok(read) => read,
            Err(error) if !self.scanning => return Err(io(error)),
            Err(_) if self.narrow => {
                self.unread = true;
                0
            }
            Err(_) => {
                self.narrow = true;
                if let Ok(read) = self
                    .file
                    .read(at + held as u64, &mut self.buffer[held..need])
                {
                    read
                } else {
                    self.unread = true;
                    0
                }
            }
        };
        self.buffer.truncate(held + read);
        Ok(self.buffer.len() >= need)
    }

    /// docs/spec/storage/outbox.md, Tail
    pub fn frame(&mut self) -> Result<Option<Laid<'_>>, StorageError> {
        let Some(total) = self.head()? else {
            return Ok(None);
        };
        let (head, tail) = (HEAD, TAG);
        let length = total - AROUND;
        if !self.fill(total)? {
            return Ok(None);
        }
        let begin = self.start;
        let at = self.at();
        let frame = &mut self.buffer[begin..begin + total];
        if let Some(sum) = self.sum.as_mut()
            && at + total as u64 <= self.summing
        {
            sum.feed(frame);
        }
        let holds = {
            let (top, rest) = frame.split_at_mut(head);
            let (payload, tag) = rest.split_at_mut(length);
            let mut nonce = [0; NONCE];
            nonce.copy_from_slice(&top[4..]);
            self.form
                .cipher
                .open(&self.form.data(at), &nonce, payload, tag)
        };
        if !holds {
            return Ok(None);
        }
        self.start += total;
        self.opened = at + total as u64;
        Ok(Some(Laid {
            at,
            bytes: &self.buffer[begin..begin + total],
            head,
            tail,
        }))
    }

    fn end_run(&mut self) {
        self.seek(self.limit, self.limit);
    }

    fn pass(&mut self) -> Result<bool, StorageError> {
        let Some(total) = self.head()? else {
            return Ok(false);
        };
        self.seek(self.at() + total as u64, self.limit);
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Tail
    fn head(&mut self) -> Result<Option<usize>, StorageError> {
        if !self.fill(HEAD)? {
            return Ok(None);
        }
        let head = &self.buffer[self.start..self.start + 4];
        let length = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let total = length + AROUND as u64;
        if length == 0 || total > self.limit.saturating_sub(self.at()) {
            return Ok(None);
        }
        Ok(usize::try_from(total).ok())
    }

    fn last_nonzero(&mut self) -> Result<Option<u64>, StorageError> {
        let mut last = None;
        loop {
            if self.start == self.buffer.len() {
                let left = self.limit.saturating_sub(self.at()).min(PIECE as u64);
                if left == 0 || !self.fill(usize::try_from(left).unwrap_or(PIECE))? {
                    return Ok(last);
                }
            }
            if let Some(at) = self.buffer[self.start..]
                .iter()
                .rposition(|&byte| byte != 0)
            {
                last = Some(self.at() + at as u64);
            }
            self.start = self.buffer.len();
        }
    }
}

struct Pieces<'f> {
    file: &'f dyn lsm::File,
    at: u64,
    buffer: Vec<u8>,
}

impl<'f> Pieces<'f> {
    fn new(file: &'f dyn lsm::File, at: u64) -> Self {
        Self {
            file,
            at,
            buffer: Vec::new(),
        }
    }

    fn end(&self) -> u64 {
        self.at + self.buffer.len() as u64
    }

    fn push(&mut self, bytes: &[u8]) -> Result<(), lsm::Error> {
        self.take(bytes, &mut |_| {})
    }

    fn seal(
        &mut self,
        bytes: &[u8],
        stream: &mut lsm::Stream,
        cipher: &Cipher,
        sum: &mut Option<lsm::Accumulator>,
    ) -> Result<(), lsm::Error> {
        self.take(bytes, &mut |part| {
            stream.seal(cipher, part);
            if let Some(sum) = sum.as_mut() {
                sum.feed(part);
            }
        })
    }

    fn take(
        &mut self,
        mut bytes: &[u8],
        work: &mut dyn FnMut(&mut [u8]),
    ) -> Result<(), lsm::Error> {
        while !bytes.is_empty() {
            let (take, rest) = bytes.split_at((PIECE - self.buffer.len()).min(bytes.len()));
            let from = self.buffer.len();
            #[cfg(feature = "counters")]
            {
                let _growth = crate::Phase::enter("outbox piece buffer growth");
                self.buffer.reserve(take.len());
            }
            self.buffer.extend_from_slice(take);
            work(&mut self.buffer[from..]);
            bytes = rest;
            if self.buffer.len() == PIECE {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), lsm::Error> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        self.file.write(self.at, &self.buffer)?;
        self.at += self.buffer.len() as u64;
        self.buffer.clear();
        Ok(())
    }
}

/// docs/spec/storage/outbox.md, Append
struct Writer<'f> {
    pieces: Pieces<'f>,
    text: String,
    sealing: Seal,
    /// docs/spec/storage/outbox.md, Version
    sum: Option<lsm::Accumulator>,
}

impl<'f> Writer<'f> {
    fn new(file: &'f dyn lsm::File, at: u64, sealing: Seal) -> Self {
        Self {
            pieces: Pieces::new(file, at),
            text: String::new(),
            sealing,
            sum: None,
        }
    }

    fn end(&self) -> u64 {
        self.pieces.end()
    }

    fn written(&mut self, frame: &Plain<'_>) -> Result<Spot, StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        frame.payload(&mut text);
        let size = text.len();
        let length = u32::try_from(size).map_err(|_| oversized())?;
        let mut head = [frame.kind(), 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let laid = self.laid(text.as_bytes(), &[(0, Piece::Head(head))]);
        self.text = text;
        let (at, length) = laid?;
        Ok(Spot {
            at,
            length,
            from: RECORD,
            size,
            weight: length,
        })
    }

    fn record(&mut self, kind: u8, body: &[u8]) -> Result<Spot, StorageError> {
        let length = u32::try_from(body.len()).map_err(|_| oversized())?;
        let mut head = [kind, 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let (at, length) = self.laid(&[], &[(0, Piece::Head(head)), (0, Piece::Bytes(body))])?;
        Ok(Spot {
            at,
            length,
            from: RECORD,
            size: body.len(),
            weight: length,
        })
    }

    fn plain(&mut self, payload: &mut dyn FnMut(&mut String)) -> Result<(u64, u64), StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        payload(&mut text);
        let laid = self.laid(text.as_bytes(), &[]);
        self.text = text;
        laid
    }

    fn laid(
        &mut self,
        text: &[u8],
        splices: &[(usize, Piece<'_>)],
    ) -> Result<(u64, u64), StorageError> {
        let long: usize = splices.iter().map(|(_, piece)| piece.bytes().len()).sum();
        let size = text.len() + long;
        let length = u32::try_from(size).map_err(|_| oversized())?;
        let at = self.end();
        let Self {
            pieces,
            sealing,
            sum,
            ..
        } = self;
        let cipher = sealing.cipher.as_ref();
        let nonce = cipher.nonce();
        let mut head = [0; HEAD];
        head[..4].copy_from_slice(&length.to_be_bytes());
        head[4..].copy_from_slice(&nonce);
        let buffered = pieces.buffer.len();
        pieces
            .buffer
            .reserve_exact((AROUND + size).min(PIECE.saturating_sub(buffered)));
        pieces.push(&head).map_err(io)?;
        let mut stream = cipher.stream(&sealing.data(at), &nonce);
        if let Some(sum) = sum.as_mut() {
            sum.feed(&head);
        }
        let mut from = 0;
        for (place, spliced) in splices {
            let place = *place;
            for part in [&text[from..place], spliced.bytes()] {
                pieces.seal(part, &mut stream, cipher, sum).map_err(io)?;
            }
            from = place;
        }
        pieces
            .seal(&text[from..], &mut stream, cipher, sum)
            .map_err(io)?;
        let tag = stream.finish();
        if let Some(sum) = sum.as_mut() {
            sum.feed(&tag);
        }
        pieces.push(&tag).map_err(io)?;
        Ok((at, (AROUND + size) as u64))
    }

    /// docs/spec/storage/outbox.md, Damaged
    fn carried(
        &mut self,
        file: u8,
        source: &dyn lsm::File,
        at: u64,
        length: usize,
        piece: &mut Vec<u8>,
    ) -> Result<Result<(), StorageError>, StorageError> {
        let size = u32::try_from(length).map_err(|_| oversized())?;
        let start = self.end();
        let Self {
            pieces, sealing, ..
        } = self;
        let cipher = sealing.cipher.as_ref();
        let nonce = cipher.nonce();
        let mut head = [0; HEAD];
        head[..4].copy_from_slice(&size.to_be_bytes());
        head[4..].copy_from_slice(&nonce);
        pieces.push(&head).map_err(io)?;
        let mut stream = cipher.stream(&sealing.placed(Place::Carried(file), start), &nonce);
        let mut done = 0;
        while done < length {
            piece.resize((length - done).min(PIECE), 0);
            let read = match source.read(at + done as u64, piece) {
                Ok(read) => read,
                Err(error) => return Ok(Err(io(error))),
            };
            piece[read..].fill(0);
            pieces
                .seal(piece, &mut stream, cipher, &mut None)
                .map_err(io)?;
            done += piece.len();
        }
        pieces.push(&stream.finish()).map_err(io).map(Ok)
    }

    /// docs/spec/storage/outbox.md, Shelved
    fn rewind(&mut self, at: u64) {
        self.pieces.buffer.clear();
        self.pieces.at = at;
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.flush()?;
        if bytes.is_empty() {
            return Ok(());
        }
        self.pieces.file.write(self.pieces.at, bytes).map_err(io)?;
        self.pieces.at += bytes.len() as u64;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        self.pieces.flush().map_err(io)
    }
}

/// docs/spec/storage/outbox.md, Items, Shelved
pub struct Items {
    reader: Reader,
    runs: Vec<(u64, u64)>,
    identity: String,
    whole: bool,
    run: usize,
    from: u64,
    end: u64,
    rest: u64,
    open: bool,
    pub damaged: Vec<(u64, u64)>,
}

impl Items {
    fn new(file: Arc<dyn lsm::File>, form: Seal, runs: Vec<(u64, u64)>, identity: &str) -> Self {
        let reader = Reader::new(file, form, 0, 0);
        Self {
            reader,
            runs,
            identity: identity.to_owned(),
            whole: true,
            run: 0,
            from: 0,
            end: 0,
            rest: 0,
            open: false,
            damaged: Vec::new(),
        }
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub fn next(&mut self) -> Result<Option<Keep>, StorageError> {
        self.done()?;
        loop {
            while self.reader.at() >= self.reader.limit {
                let Some(&(at, length)) = self.runs.get(self.run) else {
                    return Ok(None);
                };
                self.run += 1;
                self.reader.seek(at, at + length);
            }
            let at = self.reader.at();
            let Some(frame) = self.reader.frame()? else {
                if !self.reader.pass()? {
                    self.reader.end_run();
                }
                self.damaged.push((at, self.reader.at() - at));
                continue;
            };
            let Ok(keep) = Keep::decode(frame.payload(), &self.identity, self.whole) else {
                self.damaged.push((at, self.reader.at() - at));
                continue;
            };
            self.from = at;
            self.rest = match &keep {
                Keep::File { size, .. } => *size,
                Keep::Row { .. }
                | Keep::Pair { .. }
                | Keep::Gone { .. }
                | Keep::Rejected { .. }
                | Keep::Retracted { .. }
                | Keep::Job { .. }
                | Keep::Framed { .. }
                | Keep::Pushed { .. } => 0,
            };
            self.open = true;
            return Ok(Some(keep));
        }
    }

    pub fn chunk(&mut self) -> Result<Option<&[u8]>, StorageError> {
        if self.rest == 0 {
            return Ok(None);
        }
        let Some(frame) = self.reader.frame()? else {
            return Err(unreadable("a kept file's chunk is cut short"));
        };
        let payload = frame.payload();
        self.rest = self
            .rest
            .checked_sub(payload.len() as u64)
            .ok_or_else(|| unreadable("a kept file's chunks pass its size"))?;
        Ok(Some(payload))
    }

    pub fn done(&mut self) -> Result<(u64, u64), StorageError> {
        if self.open {
            while self.rest > 0 {
                let at = self.reader.at();
                if !self.reader.pass()? {
                    self.reader.end_run();
                    self.damaged.push((at, self.reader.at() - at));
                    self.rest = 0;
                    self.open = false;
                    self.end = at;
                    return Ok((self.from, at - self.from));
                }
                let around = AROUND as u64;
                self.rest = self.rest.saturating_sub(self.reader.at() - at - around);
            }
            self.open = false;
            self.end = self.reader.at();
        }
        Ok((self.from, self.end - self.from))
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub fn abandon(&mut self) -> Result<(), StorageError> {
        let extent = self.done()?;
        self.damaged.push(extent);
        Ok(())
    }

    pub const fn damaged(&self) -> usize {
        self.damaged.len()
    }

    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }

    pub(crate) const fn after(&self) -> At {
        At {
            run: self.run,
            offset: self.end,
            limit: self.reader.limit,
        }
    }

    pub(crate) const fn before(&self) -> At {
        At {
            run: self.run,
            offset: self.from,
            limit: self.reader.limit,
        }
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn reopened(&self, at: At) -> Self {
        let mut items = Self::new(
            Arc::clone(&self.reader.file),
            self.reader.form.clone(),
            self.runs.clone(),
            &self.identity,
        );
        items.run = at.run;
        items.reader.seek(at.offset, at.limit);
        items.from = at.offset;
        items.end = at.offset;
        items
    }
}

/// docs/spec/storage/outbox.md, Restored
#[derive(Clone, Copy, Default)]
pub(crate) struct At {
    run: usize,
    offset: u64,
    limit: u64,
}

struct Call {
    id: String,
    identity: String,
    spot: Spot,
    stands: Vec<Option<usize>>,
    stance: Stance,
}

/// docs/spec/storage/outbox.md, Named, Parked
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stance {
    Named,
    Parked,
    Gated,
}

/// docs/spec/storage/outbox.md, Base
struct Stood {
    spot: Spot,
    row: Row,
    uses: usize,
    newest: bool,
    counted: bool,
}

/// docs/spec/storage/outbox.md, Base
#[derive(Default)]
struct Part {
    calls: usize,
    bases: Vec<usize>,
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
pub struct Rows {
    calls: Vec<Option<Call>>,
    at: FxHashMap<String, usize>,
    stood: Vec<Stood>,
    /// docs/spec/storage/outbox.md, Base
    keys: FxHashMap<Row, usize>,
    parts: FxHashMap<String, Part>,
    /// docs/spec/storage/outbox.md, Kept
    items: FxHashMap<Row, Spot>,
    /// docs/spec/storage/outbox.md, Kept
    records: FxHashMap<(u64, usize), usize>,
    /// docs/spec/storage/outbox.md, Named, Parked
    vacated: Option<(String, usize, Stance)>,
    /// docs/spec/storage/outbox.md, Compact
    saved: Option<Saved>,
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    read: std::cell::Cell<u64>,
}

/// docs/spec/storage/outbox.md, Compact
struct Saved {
    below: usize,
    calls: FxHashMap<usize, Call>,
    stood: usize,
    bases: FxHashMap<usize, Began>,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy)]
struct Began {
    counted: bool,
    newest: bool,
}

impl Stood {
    /// docs/spec/storage/outbox.md, Compact
    const fn began(&self) -> Began {
        Began {
            counted: self.counted,
            newest: self.counted && self.newest,
        }
    }
}

impl Rows {
    /// docs/spec/storage/outbox.md, Compact
    fn save(&mut self, base: usize) {
        if let Some(saved) = &mut self.saved
            && base < saved.stood
            && let Some(stood) = self.stood.get(base)
        {
            saved.bases.entry(base).or_insert_with(|| stood.began());
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn began(&self, base: usize) -> Option<Began> {
        #[cfg(feature = "counters")]
        self.read.set(self.read.get() + 1);
        let saved = self.saved.as_ref().filter(|saved| base < saved.stood)?;
        saved
            .bases
            .get(&base)
            .copied()
            .or_else(|| self.stood.get(base).map(Stood::began))
    }

    /// docs/spec/storage/outbox.md, Live
    fn weigh(&mut self, base: usize, live: &mut u64, dead: &mut u64) {
        let calls = |identity: &str| self.parts.get(identity).map_or_default(|part| part.calls);
        let Some(stood) = self.stood.get(base) else {
            return;
        };
        let counted = stood.uses > 0 || (stood.newest && calls(&stood.row.0) > 0);
        let weight = stood.spot.weight;
        let Some(stood) = self.stood.get_mut(base) else {
            return;
        };
        if counted == stood.counted {
            return;
        }
        self.save(base);
        let Some(stood) = self.stood.get_mut(base) else {
            return;
        };
        stood.counted = counted;
        if counted {
            *dead -= weight;
            *live += weight;
        } else {
            *live -= weight;
            *dead += weight;
        }
    }
}

/// docs/spec/storage/outbox.md, Batch
#[derive(Clone, Copy)]
struct Batch {
    sequence: u64,
    spot: Spot,
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
pub struct Index {
    rows: Looked,
    /// docs/spec/storage/outbox.md, Renames
    bound: FxHashMap<String, FxHashMap<String, String>>,
    /// docs/spec/storage/outbox.md, Renames
    renamed: FxHashMap<String, Vec<String>>,
    rewrites: u64,
    pub kept: Kept,
    listed: u64,
    /// docs/spec/storage/outbox.md, Compact
    called: u64,
    pub dead: u64,
    calls: u64,
    /// docs/spec/storage/outbox.md, Compact
    waits: u64,
    /// docs/spec/storage/outbox.md, Batch
    store: Option<[u8; 16]>,
    floor: Option<([u8; 16], u64)>,
    batches: std::collections::VecDeque<Batch>,
    /// docs/spec/storage/outbox.md, Compact
    batched: u64,
    /// docs/spec/storage/outbox.md, Rot
    rot: Option<u64>,
    /// docs/spec/storage/outbox.md, Rot; docs/spec/storage/end.md, Sync
    passed: Vec<(u64, u64)>,
    /// docs/spec/storage/outbox.md, Kept
    itemed: u64,
}

impl Index {
    fn scanning() -> Self {
        Self {
            rows: Looked::Transient(Rows::default()),
            ..Self::default()
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn sized(calls: usize, stood: usize) -> Self {
        let mut at = FxHashMap::default();
        at.reserve(calls);
        Self {
            rows: Looked::Transient(Rows {
                calls: Vec::with_capacity(calls),
                at,
                stood: Vec::with_capacity(stood),
                ..Rows::default()
            }),
            ..Self::default()
        }
    }

    /// docs/spec/storage/outbox.md, Live
    fn frame(
        &mut self,
        (at, length): (u64, u64),
        payload: &[u8],
        each: &mut dyn FnMut(&Record<'_>),
    ) -> Result<(), StorageError> {
        let records = records(payload)?;
        let whole = records.len() == 1;
        let mut weights = 0;
        for (record, from, size) in records {
            each(&record);
            let weight = if whole {
                length
            } else {
                (RECORD + size) as u64
            };
            weights += weight;
            let spot = Spot {
                at,
                length,
                from,
                size,
                weight,
            };
            self.record(record, spot)?;
        }
        self.dead += length.saturating_sub(weights);
        Ok(())
    }

    fn record(&mut self, record: Record<'_>, spot: Spot) -> Result<(), StorageError> {
        match record {
            Record::Plain(plain) => {
                self.take(plain, spot);
                Ok(())
            }
            Record::Coded { id, identity, body } => self.take_coded(&id, identity, body, spot),
            Record::Based {
                identity,
                table,
                key,
            } => {
                self.take_based((identity.to_owned(), table.to_owned(), key), spot);
                Ok(())
            }
            Record::Store(store) => {
                self.take_store(store, spot.weight);
                Ok(())
            }
            Record::Batch { sequence, .. } => {
                self.take_batch(sequence, spot);
                Ok(())
            }
            Record::Items(keys) => {
                self.take_items(keys, spot);
                Ok(())
            }
        }
    }

    fn take(&mut self, frame: Plain<'_>, spot: Spot) {
        match frame {
            Plain::Settled(ids) => {
                self.take_settled(ids.len(), &mut ids.iter().map(String::as_str), spot.weight);
            }
            Plain::Bound { identity, pairs } => self.take_bound(&identity, &pairs, spot.weight),
            Plain::Kept(kept) => self.take_kept(kept.into_owned(), spot.weight),
        }
    }

    fn taken(&mut self, taken: Taken<'_>, spot: Spot) -> Result<(), StorageError> {
        match taken {
            Taken::Call { id, identity, body } => self.take_coded(id, identity, body, spot),
            Taken::Based(identity, body) => {
                let (_, table, key) = Based::head(body)?;
                self.take_based((identity.to_owned(), table.to_owned(), key), spot);
                Ok(())
            }
            Taken::Settled(frames) => {
                self.take_settled(frames.len(), &mut Frame::settled(frames), spot.weight);
                Ok(())
            }
            Taken::Bound(identity, pairs) => {
                self.take_bound(identity, pairs, spot.weight);
                Ok(())
            }
            Taken::Store(store) => {
                self.take_store(store, spot.weight);
                Ok(())
            }
            Taken::Batch(sequence) => {
                self.take_batch(sequence, spot);
                Ok(())
            }
            Taken::Item(body) => {
                self.take_items(Item::keys(body)?, spot);
                Ok(())
            }
            Taken::Kept(kept) => {
                self.take_kept(kept.clone(), spot.weight);
                Ok(())
            }
        }
    }

    /// docs/spec/storage/outbox.md, Index
    fn take_coded(
        &mut self,
        id: &str,
        identity: &str,
        body: &[u8],
        spot: Spot,
    ) -> Result<(), StorageError> {
        let (stands, stance) = if self.rows.rows().is_some() {
            Called::decode(body)?.stands()
        } else {
            (Vec::new(), Stance::Parked)
        };
        self.take_call(id, identity, (&stands, stance), spot);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Coded, Named
    fn take_call(
        &mut self,
        id: &str,
        identity: &str,
        (stands, stance): (&[(String, String)], Stance),
        spot: Spot,
    ) {
        let Some(held) = self.rows.rows_mut() else {
            self.called += spot.weight;
            self.calls += 1;
            return;
        };
        // docs/spec/storage/outbox.md, Live
        if held.at.contains_key(id) {
            self.dead += spot.weight;
            return;
        }
        let part = held.parts.entry(identity.to_owned()).or_default();
        part.calls += 1;
        let mut waking = if part.calls == 1 {
            part.bases.clone()
        } else {
            Vec::new()
        };
        let mut stood = Vec::with_capacity(stands.len());
        for (table, key) in stands {
            let base = held
                .keys
                .get(&(identity.to_owned(), table.clone(), key.clone()))
                .copied();
            if let Some(base) = base
                && let Some(stands) = held.stood.get_mut(base)
            {
                stands.uses += 1;
                waking.push(base);
            }
            stood.push(base);
        }
        for base in waking {
            held.weigh(base, &mut self.called, &mut self.dead);
        }
        self.called += spot.weight;
        self.calls += 1;
        let call = Some(Call {
            id: id.to_owned(),
            identity: identity.to_owned(),
            spot,
            stands: stood,
            stance,
        });
        let vacated = held
            .vacated
            .take()
            .filter(|(vacated, _, was)| {
                vacated == id && (*was == Stance::Named) == (stance == Stance::Named)
            })
            .map(|(_, at, _)| at);
        if let Some((at, entry)) =
            vacated.and_then(|at| held.calls.get_mut(at).map(|entry| (at, entry)))
        {
            *entry = call;
            held.at.insert(id.to_owned(), at);
        } else {
            held.at.insert(id.to_owned(), held.calls.len());
            held.calls.push(call);
        }
    }

    /// docs/spec/storage/outbox.md, Base
    fn take_based(&mut self, row: Row, spot: Spot) {
        let Some(held) = self.rows.rows_mut() else {
            self.called += spot.weight;
            return;
        };
        self.dead += spot.weight;
        let base = held.stood.len();
        let identity = row.0.clone();
        held.stood.push(Stood {
            spot,
            row: row.clone(),
            uses: 0,
            newest: true,
            counted: false,
        });
        if let Some(before) = held.keys.insert(row, base) {
            held.save(before);
            if let Some(stood) = held.stood.get_mut(before) {
                stood.newest = false;
            }
            held.weigh(before, &mut self.called, &mut self.dead);
        }
        held.parts.entry(identity).or_default().bases.push(base);
        held.weigh(base, &mut self.called, &mut self.dead);
    }

    fn take_settled(&mut self, count: usize, ids: &mut dyn Iterator<Item = &str>, weight: u64) {
        self.dead += weight;
        let Some(held) = self.rows.rows_mut() else {
            let settled = (count as u64).min(self.calls);
            if settled > 0 {
                let share = if settled == self.calls {
                    self.called
                } else {
                    self.called / self.calls * settled
                };
                self.called -= share;
                self.dead += share;
                self.calls -= settled;
            }
            return;
        };
        for id in ids {
            let Some((index, call)) = held
                .at
                .remove(id)
                .and_then(|index| held.calls[index].take().map(|call| (index, call)))
            else {
                continue;
            };
            held.vacated = Some((call.id.clone(), index, call.stance));
            self.calls -= 1;
            self.called -= call.spot.weight;
            self.dead += call.spot.weight;
            for &base in call.stands.iter().flatten() {
                if let Some(stood) = held.stood.get_mut(base) {
                    stood.uses -= 1;
                }
                held.weigh(base, &mut self.called, &mut self.dead);
            }
            // docs/spec/storage/outbox.md, Base
            if let Some(part) = held.parts.get_mut(&call.identity) {
                part.calls -= 1;
                if part.calls == 0 {
                    for base in std::mem::take(&mut part.bases) {
                        held.save(base);
                        let Some(stood) = held.stood.get_mut(base) else {
                            continue;
                        };
                        if stood.newest {
                            stood.newest = false;
                            if held.keys.get(&stood.row) == Some(&base) {
                                held.keys.remove(&stood.row);
                            }
                        }
                        held.weigh(base, &mut self.called, &mut self.dead);
                    }
                }
            }
            // docs/spec/storage/outbox.md, Compact
            if let Some(saved) = &mut held.saved
                && index < saved.below
            {
                saved.calls.entry(index).or_insert(call);
            }
        }
    }

    /// docs/spec/storage/outbox.md, Kept
    fn take_items(&mut self, keys: Vec<Row>, spot: Spot) {
        self.itemed += spot.weight;
        let Some(held) = self.rows.rows_mut() else {
            return;
        };
        held.records.insert((spot.at, spot.from), keys.len());
        for key in keys {
            let Some(older) = held.items.insert(key, spot) else {
                continue;
            };
            let at = (older.at, older.from);
            if let Some(live) = held.records.get_mut(&at) {
                *live -= 1;
                if *live == 0 {
                    held.records.remove(&at);
                    self.itemed -= older.weight;
                    self.dead += older.weight;
                }
            }
        }
    }

    fn take_bound(&mut self, identity: &str, pairs: &[(String, String)], weight: u64) {
        self.dead += weight;
        if pairs.is_empty() {
            return;
        }
        let fresh = !self.renamed.contains_key(identity);
        self.renamed
            .entry(identity.to_owned())
            .or_default()
            .extend(pairs.iter().map(|(from, _)| from.clone()));
        if fresh {
            self.rewrites = self.rewriting(&self.kept);
        }
        self.bound
            .entry(identity.to_owned())
            .or_default()
            .extend(pairs.iter().cloned());
    }

    /// docs/spec/storage/outbox.md, Renames
    fn bound(&self, identity: &str) -> &FxHashMap<String, String> {
        self.bound.get(identity).unwrap_or(&UNBOUND)
    }

    /// docs/spec/storage/outbox.md, Shelved
    fn take_kept(&mut self, kept: Kept, weight: u64) {
        self.dead += self.listed;
        self.listed = if kept.any() {
            weight
        } else {
            self.dead += weight;
            0
        };
        self.rewrites = self.rewriting(&kept);
        self.kept = kept;
    }

    /// docs/spec/storage/outbox.md, Batch
    fn take_store(&mut self, store: [u8; 16], weight: u64) {
        self.dead += weight;
        if self.store == Some(store) {
            return;
        }
        self.dead += std::mem::take(&mut self.batched);
        self.batches.clear();
        self.store = Some(store);
        self.rot = None;
    }

    /// docs/spec/storage/outbox.md, Rot
    fn take_rot(&mut self, at: u64, weight: u64) {
        self.dead += weight;
        self.rot = Some(at);
        self.passed.push((at, weight));
    }

    /// docs/spec/storage/end.md, Torn
    fn lost(&self, store: &[u8; 16]) -> bool {
        self.rot.is_some_and(|rot| {
            self.store != Some(*store)
                || self.batches.front().is_none_or(|batch| batch.spot.at < rot)
        })
    }

    fn take_batch(&mut self, sequence: u64, spot: Spot) {
        let below = self
            .floor
            .is_some_and(|(of, floor)| Some(of) == self.store && sequence < floor);
        if self.store.is_none() || below {
            self.dead += spot.weight;
            return;
        }
        self.batched += spot.weight;
        self.batches.push_back(Batch { sequence, spot });
    }

    /// docs/spec/storage/outbox.md, Recycled
    fn retire(&mut self, store: [u8; 16], floor: u64) {
        let floor = match self.floor {
            Some((of, before)) if of == store => before.max(floor),
            _ => floor,
        };
        self.floor = Some((store, floor));
        if self.store != Some(store) {
            return;
        }
        while let Some(batch) = self.batches.pop_front_if(|batch| batch.sequence < floor) {
            self.batched -= batch.spot.weight;
            self.dead += batch.spot.weight;
        }
    }

    fn rewriting(&self, kept: &Kept) -> u64 {
        kept.runs
            .iter()
            .filter(|run| self.renamed.contains_key(&run.identity))
            .map(|run| run.length)
            .sum()
    }

    /// docs/spec/storage/outbox.md, Compact
    pub const fn live(&self) -> u64 {
        self.called + self.batched + self.listed + self.itemed
    }

    /// docs/spec/storage/outbox.md, Compact
    fn due(&self, end: u64) -> bool {
        end >= self.waits && self.dead >= (self.live() + self.rewrites).max(RESERVE as u64)
    }
}

struct Scanned {
    index: Index,
    end: u64,
    last: Option<u64>,
    /// docs/spec/storage/outbox.md, Left
    unread: bool,
    known: FxHashSet<String>,
}

impl Scanned {
    /// docs/spec/storage/end.md, Sync
    fn reach(&self, epoch: u64) -> Reach {
        Reach {
            epoch,
            end: self.end,
            rots: self.index.passed.clone(),
        }
    }
}

enum Scan {
    Holds(Box<Scanned>),
    /// docs/spec/storage/outbox.md, Current
    Damaged,
    /// docs/spec/storage/outbox.md, Left
    Unread,
}

/// docs/spec/storage/outbox.md, Current, Incompatible
fn entered(
    at: u64,
    region: u64,
    summed: bool,
    refused: &mut Option<StorageError>,
) -> Result<bool, StorageError> {
    if at != region || !summed {
        return Ok(false);
    }
    refused.take().map_or(Ok(true), Err)
}

fn know(known: &mut FxHashSet<String>, record: &Record<'_>) {
    match record {
        Record::Coded { id, .. } => {
            known.insert(id.clone());
        }
        Record::Plain(Plain::Settled(ids)) => {
            known.extend(ids.iter().cloned());
        }
        _ => {}
    }
}

/// docs/spec/storage/outbox.md, Rewritten
fn repaired(file: &dyn lsm::File, header: &Header) -> Result<(), StorageError> {
    file.write(0, &header.bytes).map_err(io)?;
    file.order().map_err(io)
}

/// docs/spec/storage/outbox.md, Current, Incompatible
/// docs/spec/storage/outbox.md, Rewritten
fn written_again(
    file: &dyn lsm::File,
    header: &Header,
    end: u64,
    holding: Held,
) -> Result<(), StorageError> {
    let mut buffer = vec![0; COPY];
    let mut at = FRAMES as u64;
    while at < end {
        let length = usize::try_from(end - at).map_or(COPY, |left| left.min(COPY));
        let piece = buffer.get_mut(..length).ok_or_else(oversized)?;
        let read = file.read(at, piece).map_err(io)?;
        let piece = piece
            .get(..read)
            .filter(|piece| !piece.is_empty())
            .ok_or_else(|| unreadable("the current file ends before its frames do"))?;
        file.write(at, piece).map_err(io)?;
        at += read as u64;
    }
    let bytes = &header.bytes;
    file.write(COPY as u64, bytes).map_err(io)?;
    if holding == Held::First {
        file.order().map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    file.sync().map_err(io)
}

fn scan(
    file: &Arc<dyn lsm::File>,
    form: Seal,
    header: &Header,
    size: u64,
    knowing: bool,
) -> Result<Scan, StorageError> {
    let start = FRAMES as u64;
    let region = start.saturating_add(header.region);
    let mut reader = Reader::new(Arc::clone(file), form, start, size);
    reader.scanning = true;
    reader.sum = Some(lsm::Accumulator::new());
    reader.summing = region;
    let held = |reader: &Reader| {
        reader
            .sum
            .as_ref()
            .is_some_and(|sum| sum.finish() == header.sum)
    };
    let mut index = Index::scanning();
    let mut known = FxHashSet::default();
    // docs/spec/storage/outbox.md, Rot
    let mut passing = None;
    let mut refused = None;
    let mut checked = false;
    let damaged = |reader: &Reader| {
        if reader.unread {
            Scan::Unread
        } else {
            Scan::Damaged
        }
    };
    loop {
        let summed = !checked && reader.at() >= region && held(&reader);
        let Some(frame) = reader.frame()? else {
            if let Some((at, _)) = passing {
                reader.seek(at, size);
                break;
            }
            let at = reader.at();
            if at < region || !reader.pass()? {
                break;
            }
            if !checked {
                if !entered(at, region, summed, &mut refused)? {
                    return Ok(Scan::Damaged);
                }
                checked = true;
            }
            passing = Some((at, reader.at() - at));
            continue;
        };
        if let Some((at, weight)) = passing.take() {
            index.take_rot(at, weight);
        }
        let (at, length) = (frame.at, frame.length());
        if !checked {
            if at >= region {
                if !entered(at, region, summed, &mut refused)? {
                    return Ok(Scan::Damaged);
                }
                checked = true;
            } else if at + length > region {
                return Ok(Scan::Damaged);
            }
        }
        if refused.is_none() {
            let taken = index.frame((at, length), frame.payload(), &mut |record| {
                if knowing {
                    know(&mut known, record);
                }
            });
            if let Err(error) = taken {
                if checked {
                    return Err(error);
                }
                refused = Some(error);
            }
        }
    }
    let end = reader.at();
    if !checked && (end != region || !held(&reader)) {
        return Ok(damaged(&reader));
    }
    if let Some(error) = refused {
        return Err(error);
    }
    let unread = reader.unread;
    let last = reader.last_nonzero()?;
    Ok(Scan::Holds(Box::new(Scanned {
        index,
        end,
        last: if reader.unread {
            size.checked_sub(1)
        } else {
            last
        },
        unread,
        known,
    })))
}

pub(crate) type Latest = FxHashMap<(String, String), u64>;

/// docs/spec/storage/outbox.md, Files
pub struct Outbox {
    pub files: [Arc<dyn lsm::File>; 2],
    pub shelves: [Arc<dyn lsm::File>; 2],
    pub cipher: Arc<Cipher>,
    /// docs/spec/storage/outbox.md, Version
    id: [u8; 16],
    pub current: usize,
    pub epoch: u64,
    pub end: u64,
    /// docs/spec/storage/lifecycle.yaml, Shut
    shut: Shut,
    /// docs/spec/storage/outbox.md, Reserve
    pub held: u64,
    pub index: Index,
    pub filled: [u64; 2],
    /// docs/spec/storage/outbox.md, Kept
    stash: Stash,
    pub naming: Option<Kept>,
    named: usize,
    /// docs/spec/storage/outbox.md, Compact
    retire: [Shelf; 2],
    /// docs/spec/storage/outbox.md, Compact
    behind: Behind,
    /// docs/spec/storage/outbox.md, Compact
    pub compaction: Compaction,
    /// docs/spec/storage/outbox.md, Synced
    durability: Durability,
    /// docs/spec/storage/durability.md, Asked
    pub fencing: Handoff,
    /// docs/spec/storage/maintenance.md, Ordered
    started: u64,
    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    journal: Journal,
    /// docs/spec/storage/end.md, Sync
    synced: u64,
    /// docs/spec/storage/outbox.md, Compact
    copied: Copied,
    /// docs/spec/storage/outbox.md, Restored
    still: Weak<Still>,
    /// docs/spec/storage/outbox.md, Batch
    carry: Carry,
    /// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
    other: Other,
    renew: Renew,
    /// docs/spec/storage/outbox.md, Compact
    floor: u64,
    /// docs/spec/storage/outbox.md, Version
    region: (u64, u32),
    packer: lsm::Packer,
    /// docs/spec/storage/outbox.md, Batch
    packed: Vec<u8>,
    piece: Vec<u8>,
    pieces: Vec<(usize, Piece<'static>)>,
    records: Vec<(usize, usize, Taken<'static>)>,
    /// docs/spec/storage/end.md, Sync
    scanned: Reach,
    /// docs/spec/storage/end.md, Sync
    unsure: Option<Unsure>,
    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    fault: Fault,
    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    sought: std::cell::Cell<u64>,
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    tally: Tally,
}

/// docs/spec/storage/outbox.md, Compact
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub begun: u64,
    pub late: u64,
}

/// docs/spec/storage/end.md, Sync
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Unsure {
    epoch: u64,
    from: u64,
    to: u64,
}

/// docs/spec/storage/end.md, Sync
#[derive(Default)]
struct Reach {
    epoch: u64,
    end: u64,
    rots: Vec<(u64, u64)>,
}

/// docs/spec/storage/end.md, Sync
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Survived {
    Whole,
    Lost,
    Mixed,
}

/// docs/spec/storage/end.md, Sync
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Fault {
    #[default]
    Sound,
    Fails,
    Loses,
    Keeps,
    /// docs/spec/storage/outbox.md, Rot
    Rots,
    Met {
        kept: bool,
        lost: bool,
    },
    /// docs/spec/storage/outbox.md, Withdrawn
    Uncut(Tear),
    /// docs/spec/storage/outbox.md, Withdrawn
    Unstaged,
}

/// docs/spec/storage/outbox.md, Withdrawn, Rot
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tear {
    Whole,
    Lost,
    Rots,
}

/// docs/spec/storage/outbox.md, Restored
pub struct Pinned(#[expect(dead_code, reason = "held for its count")] Arc<Still>);

/// docs/spec/storage/outbox.md, Restored
struct Still;

/// docs/spec/storage/outbox.md, Left
#[derive(Clone, Copy, PartialEq, Eq)]
enum Renew {
    Nothing,
    /// docs/spec/storage/outbox.md, Left
    Mark,
    /// docs/spec/storage/outbox.md, Left
    Relay,
    /// docs/spec/storage/outbox.md, Left
    Record,
}

/// docs/spec/storage/outbox.md, Batch; docs/spec/storage/outbox.md, Withdrawn
enum Carry {
    Idle,
    Carried(Vec<Frame>),
    Laid {
        frames: Vec<Frame>,
        failure: Option<StorageError>,
    },
    Failed(StorageError),
}

/// docs/spec/storage/lifecycle.yaml, Copied
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copied {
    One { named: Option<usize> },
    Both,
}

impl Copied {
    const fn fenced(kept: &Kept) -> Self {
        Self::One {
            named: if kept.runs.is_empty() {
                None
            } else {
                Some(kept.file)
            },
        }
    }

    const fn laid(self, kept: &Kept) -> Self {
        match (self, Self::fenced(kept)) {
            (Self::One { named: None }, laid) => laid,
            (Self::One { named: Some(file) }, Self::One { named: Some(now) }) if file != now => {
                Self::Both
            }
            (copied, _) => copied,
        }
    }

    const fn names(self, file: usize) -> bool {
        match self {
            Self::One { named } => matches!(named, Some(at) if at == file),
            Self::Both => true,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shelf {
    Live,
    Unnamed,
    Retired,
}

impl Shelf {
    const fn unnamed(self) -> Self {
        match self {
            Self::Live | Self::Unnamed => Self::Unnamed,
            Self::Retired => Self::Retired,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Current
#[derive(Clone, Copy, PartialEq, Eq)]
enum Behind {
    Unread,
    Names(Option<usize>),
    Gone,
}

impl Behind {
    const fn opened(epoch: Option<u64>, unread: bool) -> Self {
        if epoch.is_some() || unread {
            Self::Unread
        } else {
            Self::Gone
        }
    }

    const fn replaced(kept: &Kept) -> Self {
        Self::Names(if kept.any() { Some(kept.file) } else { None })
    }

    const fn names(self, file: usize) -> bool {
        match self {
            Self::Unread => true,
            Self::Names(named) => matches!(named, Some(at) if at == file),
            Self::Gone => false,
        }
    }
}

/// docs/spec/storage/outbox.md, Kept
enum Stash {
    Idle,
    Written(Vec<Run>),
    Ended { before: Kept },
}

/// docs/spec/storage/outbox.md, Index
#[derive(Default)]
enum Looked {
    #[default]
    Unread,
    Transient(Rows),
    Held(Rows),
}

impl Looked {
    const fn rows(&self) -> Option<&Rows> {
        match self {
            Self::Unread => None,
            Self::Transient(rows) | Self::Held(rows) => Some(rows),
        }
    }

    const fn rows_mut(&mut self) -> Option<&mut Rows> {
        match self {
            Self::Unread => None,
            Self::Transient(rows) | Self::Held(rows) => Some(rows),
        }
    }

    fn hold(&mut self) {
        *self = match std::mem::take(self) {
            Self::Unread => Self::Unread,
            Self::Transient(rows) | Self::Held(rows) => Self::Held(rows),
        };
    }

    fn shed(&mut self) {
        if let Self::Transient(_) = self {
            *self = Self::Unread;
        }
    }
}

/// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
enum Other {
    Plain,
    Earlier,
    Left {
        ahead: bool,
        rejoin: Option<Box<Rejoin>>,
    },
}

impl Other {
    const fn left(&self) -> bool {
        matches!(self, Self::Left { .. })
    }

    const fn earlier(&self) -> bool {
        matches!(self, Self::Earlier)
    }
}

/// docs/spec/storage/outbox.md, Synced
#[derive(Clone, Copy, PartialEq, Eq)]
enum Durability {
    /// docs/spec/storage/outbox.md, Order
    Unwritten,
    /// docs/spec/storage/outbox.md, Synced; docs/spec/storage/durability.md, Asked
    Unsynced { epoch: u64 },
    /// docs/spec/storage/durability.md, Barrier
    Ordered { epoch: u64 },
    /// docs/spec/storage/outbox.md, Synced
    Synced,
    /// docs/spec/storage/outbox.md, Order
    Appended,
}

impl Durability {
    /// docs/spec/storage/outbox.md, Append
    const fn laid(self, epoch: u64) -> Self {
        match self {
            Self::Unwritten | Self::Unsynced { .. } | Self::Ordered { .. } => {
                Self::Unsynced { epoch }
            }
            Self::Synced | Self::Appended => Self::Appended,
        }
    }

    /// docs/spec/storage/durability.md, Barrier
    const fn ordered(self) -> Self {
        match self {
            Self::Unsynced { epoch } => Self::Ordered { epoch },
            Self::Appended => Self::Synced,
            unchanged @ (Self::Unwritten | Self::Ordered { .. } | Self::Synced) => unchanged,
        }
    }

    /// docs/spec/storage/durability.md, Asked
    const fn fenced(self, synced: u64) -> Self {
        match self {
            Self::Unsynced { epoch } if epoch == synced => Self::Appended,
            Self::Ordered { epoch } if epoch == synced => Self::Synced,
            unchanged => unchanged,
        }
    }

    /// docs/spec/storage/outbox.md, Order
    const fn owes(self) -> bool {
        matches!(self, Self::Unsynced { .. } | Self::Appended)
    }

    /// docs/spec/storage/outbox.md, Synced
    const fn kept(self) -> bool {
        matches!(self, Self::Synced | Self::Appended)
    }
}

/// docs/spec/storage/durability.md, Asked
pub enum Handoff {
    Idle,
    Asked,
    Handed {
        number: u64,
        epoch: u64,
        /// docs/spec/storage/end.md, Sync
        end: u64,
        done: Arc<std::sync::OnceLock<Result<(), lsm::Error>>>,
        again: bool,
    },
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Default)]
pub enum Compaction {
    #[default]
    Idle,
    Rows(Box<Reread>),
    Region(Box<Region>),
}

impl Compaction {
    /// docs/spec/storage/outbox.md, Compact
    fn credit(&mut self, bytes: u64) {
        match self {
            Self::Idle => {}
            Self::Rows(reread) => reread.pace.credit += bytes,
            Self::Region(region) => region.pace.credit += bytes,
        }
    }
}

/// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
pub struct Reread {
    index: Index,
    reader: Reader,
    pace: Pace,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy)]
struct Pace {
    work: u64,
    room: u64,
    credit: u64,
}

impl Pace {
    fn new(work: u64, live: u64) -> Self {
        Self {
            work,
            room: live.max(RESERVE as u64),
            credit: 0,
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn budget(&mut self) -> u64 {
        let credit = std::mem::take(&mut self.credit);
        let share = u128::from(credit) * u128::from(self.work) / u128::from(self.room);
        credit.saturating_add(u64::try_from(share).unwrap_or(u64::MAX))
    }
}

/// docs/spec/storage/outbox.md, Compact
pub struct Region {
    kept: Kept,
    /// docs/spec/storage/outbox.md, Kept
    items: Vec<(String, Spot)>,
    shelved: u64,
    unbound: Vec<String>,
    moved: Option<usize>,
    rekept: bool,
    held: bool,
    store: Option<[u8; 16]>,
    index: Index,
    at: u64,
    /// docs/spec/storage/maintenance.md, Ordered
    ordered: u64,
    buffer: Vec<u8>,
    sum: Option<lsm::Accumulator>,
    laid: Vec<bool>,
    /// docs/spec/storage/outbox.md, Base
    newest: FxHashMap<Row, usize>,
    calls: usize,
    stood: usize,
    from: u64,
    zeroed: u64,
    next: Next,
    pace: Pace,
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    late: u64,
}

/// docs/spec/storage/outbox.md, Compact
enum Next {
    Store,
    Batches(u64),
    Calls(usize),
    Bases(usize),
    Newest(usize),
    Renames(usize),
    Items(usize),
    Kept,
    Zeros,
    Tail(Box<Reader>),
}

/// docs/spec/storage/outbox.md, Left
struct Rejoin {
    file: usize,
    form: Seal,
    index: Index,
    known: FxHashSet<String>,
}

impl Outbox {
    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub(crate) const fn span(&self) -> (u64, u64) {
        (self.end, self.index.live())
    }

    /// docs/spec/storage/outbox.md, Batch, Recycled
    #[cfg(feature = "counters")]
    pub(crate) fn batched(&self) -> u64 {
        (self.index.batches.capacity() * size_of::<Batch>()) as u64
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub const fn fail(&mut self, fault: Fault) {
        self.fault = fault;
    }

    /// docs/spec/storage/outbox.md, Damaged
    #[cfg(feature = "counters")]
    pub(crate) fn rot(&mut self) -> Result<(), StorageError> {
        let Some(spot) = self
            .rows()?
            .calls
            .iter()
            .flatten()
            .map(|call| call.spot)
            .max_by_key(|spot| spot.at)
        else {
            return Ok(());
        };
        let file = self.files[self.current].as_ref();
        let at = spot.at + HEAD as u64 + 8;
        let mut byte = [0];
        file.read(at, &mut byte).map_err(io)?;
        file.write(at, &[byte[0] ^ 0x40]).map_err(io)?;
        file.sync().map_err(io)
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub(crate) const fn fault(&self) -> Fault {
        self.fault
    }

    #[cfg(feature = "counters")]
    fn faulted(&mut self) -> Result<(), StorageError> {
        if !matches!(
            self.fault,
            Fault::Fails | Fault::Loses | Fault::Keeps | Fault::Rots
        ) {
            return Ok(());
        }
        let file = self.files[self.current].as_ref();
        let mut frames = Vec::new();
        let mut at = self.synced;
        while at < self.end {
            frames.push(at);
            let mut head = [0; 4];
            file.read(at, &mut head).map_err(io)?;
            at += u64::from(u32::from_be_bytes(head)) + AROUND as u64;
        }
        let wipe = |at: u64| drop(zero(file, at, self.end.saturating_sub(at)));
        let some = !frames.is_empty();
        let (kept, lost) = match self.fault {
            Fault::Loses => {
                wipe(self.synced);
                (false, some)
            }
            Fault::Keeps => {
                wipe(frames.get(1).copied().unwrap_or(self.end));
                (some, frames.len() > 1)
            }
            Fault::Rots => {
                if let Some(&first) = frames.first() {
                    let mut byte = [0];
                    file.read(first + HEAD as u64, &mut byte).map_err(io)?;
                    drop(file.write(first + HEAD as u64, &[byte[0] ^ 0x40]));
                }
                (frames.len() > 1, some)
            }
            _ => (some, false),
        };
        self.fault = Fault::Met { kept, lost };
        Err(indeterminate())
    }

    /// docs/spec/storage/end.md, Sync
    pub fn reaches(&self, unsure: Unsure) -> Survived {
        let Reach { epoch, end, rots } = &self.scanned;
        let Unsure { from, to, .. } = unsure;
        if *epoch != unsure.epoch {
            return Survived::Mixed;
        }
        let stop = (*end).min(to);
        let rotted: u64 = rots
            .iter()
            .filter(|(at, _)| (from..stop).contains(at))
            .map(|(_, weight)| weight)
            .sum();
        if from >= to || (*end >= to && rotted == 0) {
            Survived::Whole
        } else if stop.saturating_sub(from) <= rotted {
            Survived::Lost
        } else {
            Survived::Mixed
        }
    }

    /// docs/spec/storage/end.md, Sync
    pub const fn unsure(&self) -> Option<Unsure> {
        self.unsure
    }

    /// docs/spec/storage/end.md, Sync
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unsured(&mut self, from: u64, to: u64) -> StorageError {
        self.unsure = Some(Unsure {
            epoch: self.epoch,
            from,
            to,
        });
        indeterminate()
    }

    /// docs/spec/storage/outbox.md, Key
    pub fn open(files: [Arc<dyn lsm::File>; 4], cipher: Arc<Cipher>) -> Result<Self, StorageError> {
        let [first, second, kept, other] = files;
        let files = [first, second];
        let shelves = [kept, other];
        let mut headers = Vec::with_capacity(2);
        let mut unread = [false; 2];
        let mut other = false;
        for (index, file) in files.iter().enumerate() {
            match Header::read(file.as_ref(), &cipher)? {
                Headed::Holds(header, holding) => headers.push((index, header, holding)),
                Headed::Unread => unread[index] = true,
                Headed::Other => other = true,
                Headed::Absent => {}
            }
        }
        headers
            .sort_unstable_by_key(|(_, header, _)| std::cmp::Reverse((header.left, header.epoch)));
        let mut epochs = [None; 2];
        for (index, header, _) in &headers {
            epochs[*index] = Some(header.epoch);
        }
        let filled = [
            shelves[0].size().map_err(io)?,
            shelves[1].size().map_err(io)?,
        ];
        let floor = epochs[0].max(epochs[1]).unwrap_or(0);
        let mut outbox = Self::new(files, shelves, cipher, filled, floor);
        let mut headers: Vec<Option<(usize, Header, Held)>> =
            headers.into_iter().map(Some).collect();
        for slot in 0..headers.len() {
            let Some((index, header, holding)) = headers[slot].take() else {
                continue;
            };
            let size = outbox.files[index].size().map_err(io)?;
            outbox.id = header.id;
            let form = outbox.sealing(Place::Calls(header.epoch));
            let scanned = match scan(&outbox.files[index], form, &header, size, header.left)? {
                Scan::Holds(scanned) => *scanned,
                Scan::Unread => {
                    unread[index] = true;
                    continue;
                }
                Scan::Damaged => continue,
            };
            let other = 1 - index;
            outbox.behind = Behind::opened(epochs[other], unread[other]);
            outbox.current = index;
            outbox.epoch = header.epoch;
            outbox.region = (header.region, header.sum);
            (outbox.end, outbox.started, outbox.synced) = (scanned.end, scanned.end, scanned.end);
            outbox.scanned = scanned.reach(header.epoch);
            outbox.held = size;
            outbox.index = scanned.index;
            outbox.index.rows.hold();
            let left = header.left || unread[other];
            if scanned.unread {
                if left {
                    return Err(unrenewed());
                }
                outbox.renew = Renew::Relay;
                // docs/spec/storage/outbox.md, Order
                outbox.durability = Durability::Unsynced {
                    epoch: outbox.epoch,
                };
            } else {
                outbox.reopen(&header, holding, scanned.last, size)?;
                if !header.left && left {
                    outbox.renew = Renew::Mark;
                }
            }
            for (file, shelf) in outbox.retire.iter_mut().enumerate() {
                if !outbox.index.kept.names(file) {
                    *shelf = Shelf::Retired;
                }
            }
            let read = headers
                .iter_mut()
                .find_map(|slot| slot.take_if(|(index, _, _)| *index == other))
                .map(|(_, header, _)| header);
            let found = epochs[other];
            outbox.other =
                outbox.beside(&header, left, (unread[other], found), read, scanned.known)?;
            return Ok(outbox);
        }
        if unread[0] && unread[1] || other && unread.contains(&true) {
            return Err(unrenewed());
        }
        if other {
            return Err(outbox.reformat()?);
        }
        outbox.id = outbox.cipher.id();
        if unread.contains(&true) {
            outbox.other = Other::Left {
                ahead: false,
                rejoin: None,
            };
            outbox.renew = Renew::Record;
        }
        outbox.current = usize::from(unread[0]);
        let other = 1 - outbox.current;
        outbox.behind = Behind::opened(epochs[other], unread[other]);
        Ok(outbox)
    }

    /// docs/spec/storage/outbox.md, Frozen
    fn reformat(&self) -> Result<StorageError, StorageError> {
        for file in self.files.iter().chain(&self.shelves) {
            file.truncate(0).and_then(|()| file.sync()).map_err(io)?;
        }
        Ok(reformatted())
    }

    /// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
    fn beside(
        &self,
        header: &Header,
        left: bool,
        (unread, found): (bool, Option<u64>),
        read: Option<Header>,
        known: FxHashSet<String>,
    ) -> Result<Other, StorageError> {
        let other = 1 - self.current;
        if left {
            let ahead = unread && !header.left && found.is_none_or(|epoch| epoch > header.epoch);
            let rejoin = if header.left && !unread {
                self.reread(other, read, known)?.map(Box::new)
            } else {
                None
            };
            return Ok(Other::Left { ahead, rejoin });
        }
        let earlier = match found {
            Some(epoch) => epoch > header.epoch,
            None => self.files[other].size().map_err(io)? > 0,
        };
        Ok(if earlier {
            Other::Earlier
        } else {
            Other::Plain
        })
    }

    fn new(
        files: [Arc<dyn lsm::File>; 2],
        shelves: [Arc<dyn lsm::File>; 2],
        cipher: Arc<Cipher>,
        filled: [u64; 2],
        floor: u64,
    ) -> Self {
        Self {
            files,
            shelves,
            cipher,
            id: [0; 16],
            current: 0,
            epoch: 0,
            end: 0,
            shut: Shut::Open,
            held: 0,
            index: Index::default(),
            filled,
            stash: Stash::Idle,
            naming: None,
            named: 0,
            retire: [Shelf::Live; 2],
            behind: Behind::Gone,
            compaction: Compaction::Idle,
            durability: Durability::Unwritten,
            fencing: Handoff::Idle,
            started: 0,
            synced: 0,
            copied: Copied::Both,
            still: Weak::new(),
            carry: Carry::Idle,
            other: Other::Plain,
            #[cfg(feature = "counters")]
            journal: Journal::Off,
            renew: Renew::Nothing,
            floor,
            region: (0, lsm::Accumulator::new().finish()),
            packer: lsm::Packer::default(),
            packed: Vec::new(),
            piece: Vec::new(),
            pieces: Vec::new(),
            records: Vec::new(),
            scanned: Reach::default(),
            unsure: None,
            #[cfg(feature = "counters")]
            fault: Fault::Sound,
            #[cfg(feature = "counters")]
            sought: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            tally: Tally::default(),
        }
    }

    /// docs/spec/storage/outbox.md, Left
    fn reread(
        &self,
        file: usize,
        header: Option<Header>,
        known: FxHashSet<String>,
    ) -> Result<Option<Rejoin>, StorageError> {
        let mut rejoin = Rejoin {
            file,
            form: self.sealing(Place::Calls(self.epoch)),
            index: Index::scanning(),
            known,
        };
        let Some(header) = header else {
            return Ok(Some(rejoin));
        };
        let size = self.files[file].size().map_err(io)?;
        rejoin.form = Seal {
            cipher: Arc::clone(&self.cipher),
            id: header.id,
            place: Place::Calls(header.epoch),
        };
        match scan(&self.files[file], rejoin.form.clone(), &header, size, false)? {
            Scan::Holds(scanned) if !scanned.unread => {
                rejoin.index = scanned.index;
            }
            Scan::Holds(_) | Scan::Unread => return Ok(None),
            Scan::Damaged => {}
        }
        Ok(Some(rejoin))
    }

    /// docs/spec/storage/outbox.md, Left
    pub fn upgrade(&mut self) -> Result<bool, StorageError> {
        if self.renew == Renew::Mark {
            self.mark(true).map_err(aborted)?;
        }
        if self.renew != Renew::Relay {
            self.renew = Renew::Nothing;
            return Ok(false);
        }
        self.rewrite().map_err(aborted)?;
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Left
    fn rewrite(&mut self) -> Result<(), StorageError> {
        self.other = Other::Left {
            ahead: false,
            rejoin: None,
        };
        self.sync()?;
        self.compact()?;
        self.renew = Renew::Nothing;
        self.sync()
    }

    /// docs/spec/storage/outbox.md, Left
    fn mark(&mut self, left: bool) -> Result<(), StorageError> {
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            left,
            Shut::Open,
        );
        let file = self.files[self.current].as_ref();
        header.write(file).and_then(|()| file.sync()).map_err(io)?;
        self.shut = Shut::Open;
        if !left {
            self.other = Other::Plain;
        }
        Ok(())
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    fn opened(&mut self) -> Result<(), StorageError> {
        if self.shut == Shut::Open {
            return Ok(());
        }
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            Shut::Open,
        );
        header
            .lay(self.files[self.current].as_ref())
            .map_err(|_| indeterminate())?;
        self.shut = Shut::Open;
        Ok(())
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    pub(crate) fn shut(&mut self) -> Result<(), StorageError> {
        if self.end == 0 || self.shut != Shut::Open {
            return Ok(());
        }
        self.sync()?;
        let file = self.files[self.current].as_ref();
        let end = file.size().map_err(|_| indeterminate())?;
        let shut = Shut::Closed { end };
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            shut,
        );
        header
            .lay(file)
            .and_then(|()| file.sync())
            .map_err(|_| indeterminate())?;
        self.shut = shut;
        Ok(())
    }

    pub(crate) const fn rejoining(&self) -> bool {
        matches!(
            self.other,
            Other::Left {
                rejoin: Some(_),
                ..
            }
        )
    }

    /// docs/spec/storage/outbox.md, Left
    pub fn rejoin(&mut self) -> Result<(), StorageError> {
        let Other::Left { rejoin, .. } = &mut self.other else {
            return Ok(());
        };
        let Some(rejoin) = rejoin.take() else {
            return Ok(());
        };
        self.rejoined(&rejoin).map_err(aborted)
    }

    fn rejoined(&mut self, rejoin: &Rejoin) -> Result<(), StorageError> {
        self.opened()?;
        let source = (Arc::clone(&self.files[rejoin.file]), rejoin.form.clone());
        let file = Arc::clone(&self.files[self.current]);
        let mut writer = Writer::new(
            file.as_ref(),
            self.end,
            self.sealing(Place::Calls(self.epoch)),
        );
        let mut index = std::mem::take(&mut self.index);
        let laid = Self::rejoining_lay(&mut index, rejoin, &source, &mut writer)
            .and_then(|()| writer.flush());
        self.index = index;
        if let Err(error) = laid {
            return Err(self.withdraw(writer.end(), error));
        }
        self.end = writer.end();
        self.held = self.held.max(self.end);
        self.durability = self.durability.laid(self.epoch);
        self.sync()?;
        let left = self.files[rejoin.file].as_ref();
        left.truncate(0).and_then(|()| left.sync()).map_err(io)?;
        self.behind = Behind::Gone;
        self.mark(false)
    }

    fn rejoining_lay(
        index: &mut Index,
        rejoin: &Rejoin,
        source: &(Arc<dyn lsm::File>, Seal),
        writer: &mut Writer<'_>,
    ) -> Result<(), StorageError> {
        for (identity, renamed) in &rejoin.index.renamed {
            let pairs: Vec<(String, String)> = renamed
                .iter()
                .filter(|from| !index.bound(identity).contains_key(*from))
                .filter_map(|from| {
                    rejoin
                        .index
                        .bound(identity)
                        .get(from)
                        .map(|to| (from.clone(), to.clone()))
                })
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let frame = Plain::Bound {
                identity: Cow::Borrowed(identity),
                pairs: Cow::Owned(pairs),
            };
            let spot = writer.written(&frame)?;
            index.take(frame, spot);
        }
        let Some(left) = rejoin.index.rows.rows() else {
            return Ok(());
        };
        let mut newest: FxHashMap<Row, usize> = FxHashMap::default();
        for call in left.calls.iter().flatten() {
            let named = index
                .rows
                .rows()
                .is_some_and(|rows| rows.at.contains_key(&call.id));
            if named || rejoin.known.contains(&call.id) {
                continue;
            }
            // docs/spec/storage/outbox.md, Left
            let held = |base: &usize| {
                left.stood.get(*base).is_some_and(|stood| {
                    index
                        .rows
                        .rows()
                        .is_some_and(|rows| rows.keys.contains_key(&stood.row))
                })
            };
            let body = if call.stands.iter().flatten().any(held) {
                let mut called = Self::called(source, call)?;
                called.whole(&mut |nth| Self::stood_whole(source, left, call, nth))?;
                called.rename(index.bound(&call.identity));
                called.body()
            } else {
                for &base in call.stands.iter().flatten() {
                    if left
                        .stood
                        .get(base)
                        .is_none_or(|stood| newest.get(&stood.row) == Some(&base))
                    {
                        continue;
                    }
                    let (row, body) = Self::based_body(source, left, base, &index.bound)?;
                    let spot = writer.record(BASED, &body)?;
                    newest.insert(row.clone(), base);
                    index.take_based(row, spot);
                }
                Self::call_body(source, index.bound(&call.identity), call)?
            };
            let spot = writer.record(CODED, &body)?;
            index.take_coded(&call.id, &call.identity, &body, spot)?;
        }
        // docs/spec/storage/outbox.md, Base
        for (base, stood) in left.stood.iter().enumerate() {
            if stood.newest && newest.get(&stood.row).is_some_and(|&laid| laid != base) {
                let (row, body) = Self::based_body(source, left, base, &index.bound)?;
                let spot = writer.record(BASED, &body)?;
                index.take_based(row, spot);
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Base
    fn based_body(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        base: usize,
        bound: &FxHashMap<String, FxHashMap<String, String>>,
    ) -> Result<(Row, Vec<u8>), StorageError> {
        let stood = rows.stood.get(base).ok_or_else(unbased)?;
        let mut body = Self::read_at(source, stood.spot)?;
        let bound = bound.get(&stood.row.0);
        let unnamed = Based::head(&body)?.0.is_none();
        if unnamed || bound.is_some() {
            let mut based = Based::decode(&body, &stood.row.0)?;
            if bound.is_some_and(|bound| renamed(&mut based.value, bound)) || unnamed {
                body = based.body();
            }
        }
        Ok((stood.row.clone(), body))
    }

    /// docs/spec/storage/outbox.md, Base
    fn stood_whole(
        source: &(Arc<dyn lsm::File>, Seal),
        rows: &Rows,
        call: &Call,
        nth: usize,
    ) -> Result<Option<Object>, StorageError> {
        let Some(stood) = call
            .stands
            .get(nth)
            .copied()
            .flatten()
            .and_then(|base| rows.stood.get(base))
        else {
            return Ok(None);
        };
        match Based::decode(&Self::read_at(source, stood.spot)?, &stood.row.0)?.value {
            Value::Object(fields) => Ok(Some(fields)),
            _ => Err(unbased()),
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    const fn next(&self) -> u64 {
        if self.epoch > self.floor {
            self.epoch + 1
        } else {
            self.floor + 1
        }
    }

    pub fn sealing(&self, place: Place) -> Seal {
        Seal {
            cipher: Arc::clone(&self.cipher),
            id: self.id,
            place,
        }
    }

    fn shelf(&self, file: usize) -> Seal {
        self.sealing(Place::Kept(Self::kept(file)))
    }

    pub const fn kept(file: usize) -> u8 {
        if file == 0 { 0 } else { 1 }
    }

    /// docs/spec/storage/lifecycle.yaml, Shut; docs/spec/storage/outbox.md, Rewritten, Order
    fn reopen(
        &mut self,
        header: &Header,
        holding: Held,
        last: Option<u64>,
        size: u64,
    ) -> Result<(), StorageError> {
        let file = Arc::clone(&self.files[self.current]);
        if last.is_none()
            && header.shut == (Shut::Closed { end: size })
            && header.twin(file.as_ref())
        {
            self.shut = header.shut;
        } else {
            if holding == Held::Second {
                repaired(file.as_ref(), header)?;
            }
            self.cut(last)?;
            written_again(file.as_ref(), header, self.end, holding)?;
        }
        self.durability = Durability::Synced;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Cut; docs/spec/storage/maintenance.md, Cut
    fn cut(&self, last: Option<u64>) -> Result<(), StorageError> {
        let Some(last) = last.filter(|&last| last >= self.end) else {
            return Ok(());
        };
        let file = self.files[self.current].as_ref();
        zero(file, self.end, last + 1 - self.end).map_err(io)?;
        file.order().map_err(io)
    }

    /// docs/spec/storage/outbox.md, Append
    pub(crate) fn append(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.lay_frames(frames, None)
    }

    /// docs/spec/storage/outbox.md, Batch
    pub(crate) fn batch(
        &mut self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), lsm::Error> {
        let (frames, carried) = match std::mem::replace(&mut self.carry, Carry::Idle) {
            Carry::Carried(frames) => (frames, true),
            Carry::Idle | Carry::Laid { .. } | Carry::Failed(_) => (Vec::new(), false),
        };
        let mut packed = std::mem::take(&mut self.packed);
        let laid = self.pack(&mut packed, size, encode).and_then(|()| {
            let batch = Batched {
                store: *store,
                sequence,
                synced,
                packed: &packed,
            };
            self.lay_frames(&frames, Some(batch))
        });
        lsm::keep(&mut packed);
        self.packed = packed;
        let (failure, answer) = match laid {
            Ok(_) => (None, Ok(())),
            Err(error) => {
                let failed = if error.code() == "EMBEDDED_COMMIT_INDETERMINATE" {
                    lsm::Error::Indeterminate
                } else {
                    lsm::Error::Withdrawn
                };
                (Some(error), Err(failed))
            }
        };
        self.carry = match (carried, failure) {
            (true, failure) => Carry::Laid { frames, failure },
            (false, Some(failure)) => Carry::Failed(failure),
            (false, None) => Carry::Idle,
        };
        answer
    }

    /// docs/spec/storage/outbox.md, Batch
    fn pack(
        &mut self,
        packed: &mut Vec<u8>,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), StorageError> {
        packed.clear();
        packed.reserve_exact(lsm::Packer::room(size) + 4);
        encode(packed);
        let length = u32::try_from(packed.len()).map_err(|_| oversized())?;
        self.packer.pack_behind(packed).map_err(io)?;
        packed.extend_from_slice(&length.to_be_bytes());
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Records
    pub(crate) fn pack_items(&mut self, items: ItemRecord) -> Result<Frame, StorageError> {
        let mut packed = items.finish();
        let length = u32::try_from(packed.len()).map_err(|_| oversized())?;
        self.packer.pack_behind(&mut packed).map_err(io)?;
        packed.extend_from_slice(&length.to_be_bytes());
        Ok(Frame::Item(packed))
    }

    /// docs/spec/storage/outbox.md, Order
    pub(crate) fn carry(&mut self, frames: Vec<Frame>) {
        self.carry = Carry::Carried(frames);
    }

    /// docs/spec/storage/outbox.md, Order, Withdrawn
    pub(crate) fn uncarry(&mut self) -> (Vec<Frame>, bool) {
        match std::mem::replace(&mut self.carry, Carry::Idle) {
            Carry::Idle => (Vec::new(), false),
            Carry::Carried(frames) => (frames, false),
            Carry::Laid { frames, failure } => {
                if let Some(failure) = failure {
                    self.carry = Carry::Failed(failure);
                }
                (frames, true)
            }
            Carry::Failed(failure) => {
                self.carry = Carry::Failed(failure);
                (Vec::new(), false)
            }
        }
    }

    pub(crate) fn failure(&mut self) -> Option<StorageError> {
        match std::mem::replace(&mut self.carry, Carry::Idle) {
            Carry::Failed(failure) => Some(failure),
            carry => {
                self.carry = carry;
                None
            }
        }
    }

    /// docs/spec/storage/outbox.md, Batch
    pub(crate) fn replay(
        &mut self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), StorageError> {
        if self.renew == Renew::Relay || matches!(self.other, Other::Left { ahead: true, .. }) {
            return Err(unreplayed());
        }
        self.index.retire(*store, from);
        if self.index.lost(store) {
            return Err(lost());
        }
        let Some(first) = self
            .index
            .batches
            .front()
            .filter(|_| self.index.store == Some(*store))
        else {
            return self.settled();
        };
        let (file, form) = self.here();
        let mut reader = Reader::new(file, form, first.spot.at, self.end);
        while reader.at() < self.end {
            let Some(frame) = reader.frame()? else {
                return Err(unreadable("a frame does not read back"));
            };
            for (record, ..) in records(frame.payload())? {
                if let Record::Batch {
                    sequence,
                    synced,
                    ops,
                } = record
                    && sequence >= from
                {
                    apply(sequence, synced, &unpacked(ops)?);
                }
            }
        }
        self.settled()
    }

    /// docs/spec/storage/outbox.md, Recycled
    pub(crate) fn retire(&mut self, store: &[u8; 16], floor: u64) {
        self.index.retire(*store, floor);
        self.due_fence();
    }

    /// docs/spec/storage/durability.md, Fence
    pub fn synced(&mut self) -> Result<(), StorageError> {
        self.durability = self.durability.laid(self.epoch);
        self.sync()
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    fn lay_frames(
        &mut self,
        frames: &[Frame],
        batch: Option<Batched<'_>>,
    ) -> Result<u64, StorageError> {
        let empty = frames.is_empty() && batch.is_none();
        let naming = self.renaming(frames);
        if empty && naming.is_none() {
            return Ok(self.end);
        }
        self.opened()?;
        if self.end == 0 {
            self.start()?;
        } else if naming.is_none() {
            self.tidy()?;
        }
        #[cfg(feature = "counters")]
        if self.fault == Fault::Unstaged {
            self.fault = Fault::Sound;
            return Err(indeterminate());
        }
        #[cfg(feature = "counters")]
        let stage = crate::Phase::enter("outbox stage");
        let mut staged = Self::staging(
            naming.as_ref(),
            frames,
            std::mem::take(&mut self.pieces),
            std::mem::take(&mut self.records),
        )?;
        if let Some(batch) = batch {
            if self.index.store != Some(batch.store) {
                staged.begin(STORE, Taken::Store(batch.store))?;
                staged.piece(Piece::Fixed(batch.store));
            }
            let mut marks = [0; 16];
            marks[..8].copy_from_slice(&batch.sequence.to_be_bytes());
            marks[8..].copy_from_slice(&batch.synced.to_be_bytes());
            staged.begin(BATCH, Taken::Batch(batch.sequence))?;
            staged.piece(Piece::Fixed(marks));
            staged.piece(Piece::Bytes(batch.packed));
        }
        #[cfg(feature = "counters")]
        drop(stage);
        let file = Arc::clone(&self.files[self.current]);
        let mut writer = Writer::new(
            file.as_ref(),
            self.end,
            self.sealing(Place::Calls(self.epoch)),
        );
        writer.pieces.buffer = std::mem::take(&mut self.piece);
        let first = writer.end();
        #[cfg(feature = "counters")]
        let lay = crate::Phase::enter("outbox lay");
        let laid = match staged.lay(&mut writer) {
            Ok(laid) => laid,
            Err(error) => return Err(self.withdraw(writer.end(), error)),
        };
        #[cfg(feature = "counters")]
        drop(lay);
        #[cfg(feature = "counters")]
        let flush = crate::Phase::enter("outbox flush");
        let laid = match writer.flush().map(|()| laid) {
            Ok(laid) => laid,
            Err(error) => return Err(self.withdraw(writer.end(), error)),
        };
        #[cfg(feature = "counters")]
        if matches!(self.fault, Fault::Uncut(_)) {
            return Err(self.withdraw(writer.end(), indeterminate()));
        }
        #[cfg(feature = "counters")]
        drop(flush);
        #[cfg(feature = "counters")]
        let _index = crate::Phase::enter("outbox index");
        let end = writer.end();
        self.piece = std::mem::take(&mut writer.pieces.buffer);
        lsm::keep(&mut self.piece);
        self.durability = self.durability.laid(self.epoch);
        let rest = laid.rest();
        self.take_laid(&laid)?;
        self.index.dead += rest;
        self.compaction.credit(end - self.end);
        self.end = end;
        self.held = self.held.max(self.end);
        if naming.is_some() {
            self.named();
        }
        self.pieces = spare(laid.pieces);
        self.records = spare(laid.records);
        self.due_fence();
        Ok(first)
    }

    /// docs/spec/storage/outbox.md, Live
    fn take_laid(&mut self, laid: &Lay<'_>) -> Result<(), StorageError> {
        for &(from, size, taken) in &laid.records {
            self.index.taken(taken, laid.spot((from, size)))?;
            #[cfg(feature = "counters")]
            if let Journal::On(changed) = &mut self.journal {
                changed.take(taken);
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Synced
    fn due_fence(&mut self) {
        if matches!(self.fencing, Handoff::Idle) && self.unkept() && self.compacting() {
            self.fencing = Handoff::Asked;
        }
    }

    fn named(&mut self) {
        self.naming = None;
        self.named = 0;
        self.copied = self.copied.laid(&self.index.kept);
        for shelf in &mut self.retire {
            if *shelf == Shelf::Unnamed || !self.index.kept.any() {
                *shelf = Shelf::Retired;
            }
        }
        if self.index.kept.any() {
            self.retire[self.index.kept.file] = Shelf::Live;
        }
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear
    fn renaming(&mut self, frames: &[Frame]) -> Option<Kept> {
        let mut kept = None;
        for frame in frames {
            if let Frame::Cleared(identity) = frame {
                kept.get_or_insert_with(|| self.kept_now().clone())
                    .runs
                    .retain(|run| run.identity != *identity);
            }
        }
        if kept.is_some() {
            self.abandon();
        }
        kept.or_else(|| self.naming.clone())
    }

    /// docs/spec/storage/outbox.md, Kept; docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn clear(&mut self, identity: &str) -> Result<Vec<Frame>, StorageError> {
        let mut frames = Vec::with_capacity(2);
        if self.index.itemed > 0 {
            let mut record = ItemRecord::new(identity);
            let mut held = false;
            for (_, table, id) in (self.rows()?.items.keys()).filter(|(of, ..)| of == identity) {
                held = true;
                if table.is_empty() {
                    record.retracted(id);
                } else {
                    record.gone(table, id);
                }
            }
            if held {
                frames.push(self.pack_items(record)?);
            }
        }
        if self
            .kept_now()
            .runs
            .iter()
            .any(|run| run.identity == identity)
        {
            frames.push(Frame::Cleared(identity.to_owned()));
        }
        Ok(frames)
    }

    pub(crate) const fn naming(&self) -> bool {
        self.naming.is_some()
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn naming_restored(&self) -> usize {
        self.named
    }

    #[cfg(feature = "counters")]
    pub fn due(&self) -> bool {
        self.end > 0 && self.compacting()
    }

    #[cfg(feature = "counters")]
    pub fn probe(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.append(frames)
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn rot_base(&mut self) -> Result<bool, StorageError> {
        self.sync()?;
        let Some(at) = self.rows()?.stood.iter().map(|stood| stood.spot.at).min() else {
            return Ok(false);
        };
        let file = &self.files[self.current];
        let at = at + HEAD as u64 + 8;
        let mut byte = [0; 1];
        file.read(at, &mut byte).map_err(io)?;
        byte[0] ^= 0x40;
        file.write(at, &byte).map_err(io)?;
        file.sync().map_err(io)?;
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub const fn tally(&self) -> Tally {
        self.tally
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn counted(&mut self) -> Result<usize, StorageError> {
        Ok(self
            .rows()?
            .stood
            .iter()
            .filter(|stood| stood.counted)
            .count())
    }

    /// docs/spec/storage/outbox.md, Frame, Records, Coded
    #[cfg(feature = "counters")]
    pub fn anatomy(&mut self) -> Result<Anatomy, StorageError> {
        self.sync()?;
        let mut anatomy = Anatomy {
            file: self.end,
            batched: self.index.batched,
            live: self.index.live(),
            dead: self.index.dead,
            ..Anatomy::default()
        };
        let (file, form) = self.here();
        let mut reader = Reader::new(file, form, FRAMES as u64, self.end);
        while reader.at() < self.end {
            let Some(frame) = reader.frame()? else {
                return Err(unreadable("a frame does not read back"));
            };
            let payload = frame.payload();
            anatomy.frames += 1;
            anatomy.sealing += frame.length() - payload.len() as u64;
            let mut at = 0;
            while let Some(&[kind, a, b, c, d]) = payload.get(at..at + RECORD) {
                let size = u32::from_be_bytes([a, b, c, d]) as usize;
                let body = payload
                    .get(at + RECORD..at + RECORD + size)
                    .ok_or_else(|| unreadable("a record is cut short"))?;
                at += RECORD + size;
                anatomy.heads += RECORD as u64;
                *anatomy.kinds.entry(kind).or_default() += size as u64;
                if kind == CODED {
                    anatomy.calls += 1;
                    anatomy.coded(body).map_err(|_| uncoded())?;
                }
            }
        }
        Ok(anatomy)
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn watch(&mut self) {
        self.journal = Journal::On(Changed::default());
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn drained(&mut self) -> Option<Changed> {
        match &mut self.journal {
            Journal::Off => None,
            Journal::On(changed) => Some(std::mem::take(changed)),
        }
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn call(&mut self, id: &str) -> Result<Option<Queued>, StorageError> {
        self.rows()?;
        let rows = self.index.rows.rows();
        rows.and_then(|rows| rows.calls.get(*rows.at.get(id)?)?.as_ref())
            .map(|call| self.queued(call))
            .transpose()
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn calls(&mut self, visit: &mut dyn FnMut(Queued)) -> Result<(), StorageError> {
        self.rows()?;
        let Some(rows) = self.index.rows.rows() else {
            return Ok(());
        };
        for call in rows.calls.iter().flatten() {
            visit(self.queued(call)?);
        }
        Ok(())
    }

    #[cfg(feature = "counters")]
    fn queued(&self, call: &Call) -> Result<Queued, StorageError> {
        let mut called = Self::called(&self.here(), call)?;
        let bound = self.index.bound(&call.identity);
        called.rename(bound);
        Ok(Queued {
            id: call.id.clone(),
            partition: call.identity.clone(),
            path: called.path,
            args: called.args,
            inserts: called
                .inserts
                .into_iter()
                .map(|(table, id)| {
                    let id = bound.get(&id).cloned().unwrap_or(id);
                    (table, id)
                })
                .collect(),
            answered: matches!(called.outcome, Outcome::Answered(..)),
            gated: match called.outcome {
                Outcome::Gated { account, .. } => Some(account),
                _ => None,
            },
        })
    }

    /// docs/spec/storage/outbox.md, Named
    #[cfg(feature = "counters")]
    pub fn vacated(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.vacated.iter().count())
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cfg(feature = "counters")]
    pub fn compact_amid(
        &mut self,
        calls: Option<usize>,
        frames: &[Frame],
    ) -> Result<(), StorageError> {
        self.region_open()?;
        loop {
            match std::mem::take(&mut self.compaction) {
                Compaction::Region(region)
                    if match (&region.next, calls) {
                        (Next::Calls(at), Some(stop)) => *at < stop,
                        (Next::Store | Next::Batches(_), _)
                        | (Next::Calls(_) | Next::Bases(_) | Next::Newest(_), None) => true,
                        _ => false,
                    } =>
                {
                    self.region_share(region, 1)?;
                }
                compaction => {
                    self.compaction = compaction;
                    break;
                }
            }
        }
        self.append(frames)?;
        while let Compaction::Region(region) = std::mem::take(&mut self.compaction) {
            self.region_share(region, u64::MAX)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    pub fn tidy(&mut self) -> Result<(), StorageError> {
        if self.end == 0 || self.other.left() {
            return Ok(());
        }
        match std::mem::take(&mut self.compaction) {
            Compaction::Idle if self.naming.is_some() || !self.compacting() || self.unkept() => {
                Ok(())
            }
            Compaction::Idle => {
                let reread = self.again();
                self.reread_share(reread, 0)
            }
            Compaction::Rows(mut reread) => {
                let budget = reread.pace.budget();
                self.reread_share(reread, budget)
            }
            Compaction::Region(mut region) => {
                let budget = region.pace.budget();
                self.region_share(region, budget)
            }
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/maintenance.md, Called
    pub(crate) fn compacts(&self) -> bool {
        if self.end == 0 || self.other.left() || self.naming.is_some() || self.draining() {
            return false;
        }
        match &self.compaction {
            Compaction::Idle => self.compacting() && !self.unkept(),
            Compaction::Rows(_) | Compaction::Region(_) => true,
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/maintenance.md, Called
    pub(crate) fn share(&mut self, bytes: u64) -> Result<bool, StorageError> {
        if !self.compacts() {
            return Ok(false);
        }
        self.opened()?;
        self.compaction.credit(bytes);
        self.tidy()?;
        Ok(self.compacts())
    }

    /// docs/spec/storage/outbox.md, Compact
    fn compacting(&self) -> bool {
        self.index.due(self.end)
            || self.durability.kept()
                && (0..self.retire.len()).any(|file| {
                    self.retire[file] == Shelf::Retired
                        && self.filled[file] > 0
                        && self.behind.names(file)
                })
    }

    /// docs/spec/storage/outbox.md, Compact
    fn settled(&mut self) -> Result<(), StorageError> {
        if self.renew != Renew::Nothing
            || self.other.left()
            || self.naming.is_some()
            || self.end == 0
            || !self.compacting()
        {
            return Ok(());
        }
        let synced = if self.unkept() { self.sync() } else { Ok(()) };
        match synced.and_then(|()| self.compact()) {
            Err(error @ StorageError::CommitIndeterminate(_)) => Err(error),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn again(&self) -> Box<Reread> {
        let mut index = Index::sized(usize::try_from(self.index.calls).unwrap_or(0), 0);
        index.floor = self.index.floor;
        Box::new(Reread {
            index,
            reader: Reader::new(
                Arc::clone(&self.files[self.current]),
                self.sealing(Place::Calls(self.epoch)),
                FRAMES as u64,
                self.end,
            ),
            pace: Pace::new(
                self.index
                    .rows
                    .rows()
                    .map_or_else(|| self.end - FRAMES as u64, |_| 0)
                    + self.index.live(),
                self.index.live(),
            ),
        })
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
    fn reread_share(&mut self, mut reread: Box<Reread>, budget: u64) -> Result<(), StorageError> {
        if self.index.rows.rows().is_none() {
            self.scan_share(&mut reread, budget)?;
            if reread.reader.at() < self.end {
                self.compaction = Compaction::Rows(reread);
                return Ok(());
            }
            let mut index = reread.index;
            if let Some((store, floor)) = self.index.floor {
                index.retire(store, floor);
            }
            self.looked(index);
            if !self.compacting() {
                self.index.waits = self.end + self.index.live();
                self.index.rows.shed();
                return Ok(());
            }
        }
        if self.unkept() || self.draining() {
            return Ok(());
        }
        self.region_begin()
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
    fn scan_share(&self, reread: &mut Reread, budget: u64) -> Result<(), StorageError> {
        let Reread { index, reader, .. } = reread;
        reader.seek(reader.at(), self.end);
        let from = reader.at();
        while reader.at() < self.end && (reader.at() == from || reader.at() - from < budget) {
            let at = reader.at();
            let Some(frame) = reader.frame()? else {
                if !self.passed(at) || !reader.pass()? {
                    return Err(unreadable("a frame does not read back"));
                }
                index.take_rot(at, reader.at() - at);
                continue;
            };
            index.frame((frame.at, frame.length()), frame.payload(), &mut |_| {})?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Index
    fn looked(&mut self, index: Index) {
        self.index.rows = index.rows;
        self.index.called = index.called;
        self.index.listed = index.listed;
        self.index.dead = index.dead;
        self.index.calls = index.calls;
        self.index.store = index.store;
        self.index.batches = index.batches;
        self.index.batched = index.batched;
        self.index.rot = index.rot;
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdraw(&mut self, to: u64, error: StorageError) -> StorageError {
        let zeros = to.min(self.held).saturating_sub(self.end);
        let file = self.files[self.current].as_ref();
        #[cfg(feature = "counters")]
        if let Fault::Uncut(tear) = std::mem::take(&mut self.fault) {
            match tear {
                Tear::Whole => {}
                Tear::Lost => drop(zero(file, self.end, to.saturating_sub(self.end))),
                Tear::Rots => {
                    let at = self.end + HEAD as u64;
                    let mut byte = [0];
                    if at < to && file.read(at, &mut byte).is_ok() {
                        drop(file.write(at, &[!byte[0]]));
                    }
                }
            }
            return self.unsured(self.end, to);
        }
        let cut = file
            .truncate(self.held)
            .and_then(|()| zero(file, self.end, zeros))
            .and_then(|()| file.sync());
        // docs/spec/storage/end.md, Sync
        if cut.is_err() {
            return self.unsured(self.end, to);
        }
        self.durability = Durability::Synced;
        (self.started, self.synced) = (self.end, self.end);
        error
    }

    /// docs/spec/storage/outbox.md, Order
    pub(crate) fn retract(&mut self, from: u64) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        {
            self.journal = Journal::Off;
        }
        let file = self.files[self.current].as_ref();
        zero(file, from, self.end.saturating_sub(from))
            .and_then(|()| file.sync())
            .map_err(|_| indeterminate())
    }

    /// docs/spec/storage/outbox.md, Coded
    fn staging<'a>(
        kept: Option<&'a Kept>,
        frames: &'a [Frame],
        pieces: Vec<(usize, Piece<'a>)>,
        records: Vec<(usize, usize, Taken<'a>)>,
    ) -> Result<Staged<'a>, StorageError> {
        let mut staged = Staged::new(
            frames.len() + 2 + usize::from(kept.is_some()),
            pieces,
            records,
        );
        if let Some(kept) = kept {
            staged.begin(KEPT, Taken::Kept(kept))?;
            Plain::Kept(Cow::Borrowed(kept)).payload(&mut staged.text);
        }
        let (mut at, mut call) = (0, 0);
        while let Some(frame) = frames.get(at) {
            at += 1;
            match frame {
                Frame::Call { id, identity, body } => {
                    staged.begin(CODED, Taken::Call { id, identity, body })?;
                    staged.piece(Piece::Bytes(body));
                }
                Frame::Based {
                    identity,
                    named,
                    body,
                } => {
                    while frames
                        .get(call)
                        .is_some_and(|frame| call < at || !matches!(frame, Frame::Call { .. }))
                    {
                        naming();
                        call += 1;
                    }
                    let next = match frames.get(call) {
                        Some(Frame::Call { identity, .. }) => Some(identity),
                        _ => None,
                    };
                    if next == Some(identity) {
                        staged.begin(BASED, Taken::Based(identity, body))?;
                        staged.piece(Piece::Bytes(&body[..*named]));
                        staged.piece(Piece::Bytes(&UNNAMED));
                    } else {
                        staged.begin(BASED, Taken::Based(identity, body))?;
                        staged.piece(Piece::Bytes(body));
                    }
                }
                Frame::Item(body) => {
                    staged.begin(ITEM, Taken::Item(body))?;
                    staged.piece(Piece::Bytes(body));
                }
                Frame::Settled(_) => {
                    let from = at - 1;
                    at = from + Frame::settled(&frames[from..]).count();
                    let run = &frames[from..at];
                    staged.begin(SETTLED, Taken::Settled(run))?;
                    staged.text.reserve(
                        SETTLED_TEXT + Frame::settled(run).map(|id| id.len() + 3).sum::<usize>(),
                    );
                    settled_payload(&mut Frame::settled(run), &mut staged.text);
                }
                Frame::Bound { identity, pairs } => {
                    staged.begin(BOUND, Taken::Bound(identity, pairs))?;
                    Plain::Bound {
                        identity: Cow::Borrowed(identity),
                        pairs: Cow::Borrowed(pairs),
                    }
                    .payload(&mut staged.text);
                }
                Frame::Cleared(_) => {}
            }
        }
        Ok(staged)
    }

    fn look(&mut self) -> Result<(), StorageError> {
        if self.end == 0 {
            self.looked(Index::scanning());
            return Ok(());
        }
        let mut reread = self.again();
        self.scan_share(&mut reread, u64::MAX)?;
        self.looked(reread.index);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Rot
    fn passed(&self, at: u64) -> bool {
        self.index
            .passed
            .binary_search_by_key(&at, |&(rot, _)| {
                #[cfg(feature = "counters")]
                self.sought.set(self.sought.get() + 1);
                rot
            })
            .is_ok()
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn sought(&self) -> u64 {
        self.sought.get()
    }

    pub fn rows(&mut self) -> Result<&Rows, StorageError> {
        if self.index.rows.rows().is_none() {
            self.look()?;
        }
        self.index.rows.hold();
        self.index
            .rows
            .rows()
            .ok_or_else(|| unreadable("a look left no rows"))
    }

    /// docs/spec/storage/outbox.md, Index
    pub fn release(&mut self) {
        if let Compaction::Region(region) = &mut self.compaction {
            region.held = false;
            return;
        }
        self.index.rows = Looked::Unread;
    }

    fn start(&mut self) -> Result<(), StorageError> {
        self.epoch = self.next();
        self.region = (0, lsm::Accumulator::new().finish());
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            Shut::Open,
        );
        let mut bytes = vec![0; FRAMES + 2 * RESERVE];
        bytes[..SHUT_HEADER].copy_from_slice(&header.bytes);
        bytes[COPY..FRAMES].copy_from_slice(&header.bytes);
        let file = &self.files[self.current];
        file.truncate(0).map_err(io)?;
        file.write(0, &bytes).map_err(io)?;
        self.index.passed.clear();
        self.end = FRAMES as u64;
        (self.started, self.synced) = (FRAMES as u64, FRAMES as u64);
        self.held = bytes.len() as u64;
        self.durability = self.durability.laid(self.epoch);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Reserve
    pub(crate) const fn reserving(&self) -> bool {
        self.end > 0 && self.held - self.end < RESERVE as u64
    }

    /// docs/spec/storage/maintenance.md, Growth
    pub fn reserve(&mut self) -> Result<u64, StorageError> {
        if !self.reserving() {
            return Ok(0);
        }
        self.opened()?;
        self.files[self.current]
            .write(self.held, &vec![0; RESERVE])
            .map_err(io)?;
        self.held += RESERVE as u64;
        Ok(RESERVE as u64)
    }

    /// docs/spec/storage/outbox.md, Compact
    /// docs/spec/storage/outbox.md, Restored
    pub fn compact_held(&mut self) -> Result<(), StorageError> {
        if self.other.left() {
            return Err(uncompacted());
        }
        if self.index.live() == 0 {
            return Ok(());
        }
        self.compact()
    }

    pub fn compact(&mut self) -> Result<(), StorageError> {
        self.region_open()?;
        while let Compaction::Region(region) = std::mem::take(&mut self.compaction) {
            self.region_share(region, u64::MAX)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_open(&mut self) -> Result<(), StorageError> {
        if let Compaction::Region(region) = std::mem::take(&mut self.compaction) {
            self.forget(&region);
        }
        if self.index.rows.rows().is_none() {
            self.look()?;
        }
        self.region_begin()
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_begin(&mut self) -> Result<(), StorageError> {
        #[cfg(feature = "counters")]
        let read = self
            .index
            .rows
            .rows()
            .map_or_default(|rows| rows.read.get());
        let kept = self
            .naming
            .clone()
            .unwrap_or_else(|| self.index.kept.clone());
        let rebound = self.rebind(&kept).map(|rebound| match rebound {
            Some((kept, unbound)) => (kept, unbound, true),
            None => (kept, Vec::new(), false),
        });
        let (kept, unbound, rekept) = match rebound {
            Ok(rebound) => rebound,
            Err(error) => {
                self.index.rows.shed();
                return Err(error);
            }
        };
        let (kept, moved) = self.reclaim(kept);
        self.retire[kept.file] = Shelf::Live;
        let mut items: Vec<(String, Spot)> = self.index.rows.rows().map_or_default(|rows| {
            let mut records = FxHashMap::default();
            for ((identity, _, _), spot) in &rows.items {
                if spot.at < self.end {
                    records
                        .entry((spot.at, spot.from))
                        .or_insert_with(|| (identity.clone(), *spot));
                }
            }
            records.into_values().collect()
        });
        items.sort_unstable_by(|one, two| {
            (&one.0, one.1.at, one.1.from).cmp(&(&two.0, two.1.at, two.1.from))
        });
        let shelved = self.filled[kept.file];
        let rekept = rekept || moved.is_some() || !items.is_empty();
        let held = matches!(self.index.rows, Looked::Held(_));
        let (calls, stood) = self.index.rows.rows_mut().map_or_default(|rows| {
            let saved = Saved {
                below: rows.calls.len(),
                calls: FxHashMap::default(),
                stood: rows.stood.len(),
                bases: FxHashMap::default(),
            };
            rows.saved = Some(saved);
            (rows.calls.len(), rows.stood.len())
        });
        let mut index = Index::sized(calls, stood);
        index.floor = self.index.floor;
        let slots = (calls + 2 * stood + unbound.len()) as u64 * RECORD as u64;
        let pace = Pace::new(slots + self.index.live(), self.index.live());
        let region = Box::new(Region {
            kept,
            items,
            shelved,
            unbound,
            moved,
            rekept,
            held,
            store: self.index.store,
            index,
            at: FRAMES as u64,
            ordered: FRAMES as u64,
            buffer: Vec::new(),
            sum: Some(lsm::Accumulator::new()),
            laid: vec![false; stood],
            newest: FxHashMap::default(),
            calls,
            stood,
            from: self.end,
            zeroed: 0,
            next: Next::Store,
            pace,
            #[cfg(feature = "counters")]
            late: 0,
        });
        self.index.rows.hold();
        #[cfg(feature = "counters")]
        {
            self.tally.begun += self
                .index
                .rows
                .rows()
                .map_or_default(|rows| rows.read.get())
                - read;
        }
        let file = Arc::clone(&self.files[1 - self.current]);
        if let Err(error) = file.truncate(0) {
            return Err(self.unlaid(&region, io(error)));
        }
        self.region_share(region, 0)
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_share(&mut self, mut region: Box<Region>, budget: u64) -> Result<(), StorageError> {
        match self.region_step(&mut region, budget) {
            Ok(None) => {
                self.compaction = Compaction::Region(region);
                Ok(())
            }
            Ok(Some(laid)) => {
                self.switch(*region, laid);
                Ok(())
            }
            Err(error) => Err(self.unlaid(&region, error)),
        }
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Base
    fn region_step(
        &self,
        region: &mut Region,
        budget: u64,
    ) -> Result<Option<(u64, u32)>, StorageError> {
        let file = Arc::clone(&self.files[1 - self.current]);
        let epoch = self.next();
        let mut writer = Writer::new(file.as_ref(), region.at, self.sealing(Place::Calls(epoch)));
        writer.pieces.buffer = std::mem::take(&mut region.buffer);
        writer.sum = region.sum.take();
        let mut spent = 0;
        let ended = loop {
            if spent > 0 && (spent >= budget || matches!(region.next, Next::Zeros)) {
                break false;
            }
            match self.region_piece(region, &mut writer)? {
                ControlFlow::Continue(bytes) => spent += bytes,
                ControlFlow::Break(ended) => break ended,
            }
        };
        if !ended {
            region.at = writer.pieces.at;
            region.buffer = std::mem::take(&mut writer.pieces.buffer);
            region.sum = writer.sum.take();
            return Ok(None);
        }
        writer.flush()?;
        if !region.items.is_empty() {
            self.shelves[region.kept.file].order().map_err(io)?;
        }
        let length = writer.end() - FRAMES as u64;
        let sum = writer.sum.as_ref().map_or_default(lsm::Accumulator::finish);
        let header = Header::new(
            &self.cipher,
            self.id,
            epoch,
            (length, sum),
            self.other.left(),
            Shut::Open,
        );
        header.whole(file.as_ref()).map_err(io)?;
        Ok(Some((length, sum)))
    }

    /// docs/spec/storage/outbox.md, Compact
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per stage of a compaction, in the order it lays them"
    )]
    fn region_piece(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
    ) -> Result<ControlFlow<bool, u64>, StorageError> {
        let held = self
            .index
            .rows
            .rows()
            .ok_or_else(|| unreadable("a compaction without its rows"))?;
        let here = self.here();
        let mut spent = 0;
        match std::mem::replace(&mut region.next, Next::Kept) {
            Next::Store => {
                if let (Some(store), false) = (region.store, self.index.batches.is_empty()) {
                    let spot = writer.record(STORE, &store)?;
                    region.index.store = Some(store);
                    region.index.dead += spot.weight;
                    spent += spot.weight;
                }
                region.next = Next::Batches(0);
            }
            Next::Batches(sequence) => {
                let at = self
                    .index
                    .batches
                    .partition_point(|batch| batch.sequence < sequence);
                region.next = match self
                    .index
                    .batches
                    .get(at)
                    .filter(|batch| batch.spot.at < region.from)
                {
                    Some(batch) => {
                        let body = Self::read_at(&here, batch.spot)?;
                        let spot = writer.record(BATCH, &body)?;
                        region.index.take_batch(batch.sequence, spot);
                        spent += spot.weight;
                        Next::Batches(batch.sequence + 1)
                    }
                    None => Next::Calls(0),
                };
            }
            Next::Calls(at) => {
                region.next = match held.calls.get(at).filter(|_| at < region.calls) {
                    Some(entry) => {
                        spent += RECORD as u64;
                        let saved = held.saved.as_ref().and_then(|saved| saved.calls.get(&at));
                        if let Some(call) = saved.or(entry.as_ref()) {
                            spent += self.region_call(region, writer, held, &here, call)?;
                        }
                        Next::Calls(at + 1)
                    }
                    None => Next::Bases(0),
                };
            }
            Next::Bases(base) => {
                region.next = match held.began(base) {
                    Some(began) => {
                        spent += RECORD as u64;
                        if began.counted && !region.laid[base] {
                            spent += self.region_base(region, writer, held, &here, base)?;
                        }
                        Next::Bases(base + 1)
                    }
                    None => Next::Newest(0),
                };
            }
            Next::Newest(base) => {
                region.next = match (held.began(base), held.stood.get(base)) {
                    (Some(began), Some(stood)) => {
                        spent += RECORD as u64;
                        if began.newest && region.newest.get(&stood.row) != Some(&base) {
                            spent += self.region_base(region, writer, held, &here, base)?;
                        }
                        Next::Newest(base + 1)
                    }
                    _ => Next::Renames(0),
                };
            }
            Next::Renames(at) => {
                region.next = if at < region.unbound.len() {
                    spent += RECORD as u64 + self.region_renames(region, writer, at)?;
                    Next::Renames(at + 1)
                } else {
                    Next::Items(0)
                };
            }
            Next::Items(at) => {
                region.next = if at < region.items.len() {
                    spent += self.region_item(region, &here, at)?;
                    Next::Items(at + 1)
                } else {
                    Next::Kept
                };
            }
            Next::Kept => {
                if region.kept.any() {
                    let frame = Plain::Kept(Cow::Borrowed(&region.kept));
                    let spot = writer.written(&frame)?;
                    region.index.take(frame, spot);
                    spent += spot.weight;
                } else {
                    region.index.kept.file = region.kept.file;
                }
                region.next = Next::Zeros;
            }
            Next::Zeros => {
                self.region_zeros(region, writer, &here)?;
                return Ok(ControlFlow::Break(false));
            }
            Next::Tail(mut reader) => {
                let copied = self.region_tail(&mut region.index, writer, &mut reader);
                region.next = Next::Tail(reader);
                return copied;
            }
        }
        Ok(ControlFlow::Continue(spent))
    }

    /// docs/spec/storage/outbox.md, Compact
    fn region_tail(
        &self,
        index: &mut Index,
        writer: &mut Writer<'_>,
        reader: &mut Reader,
    ) -> Result<ControlFlow<bool, u64>, StorageError> {
        if reader.at() >= self.end {
            return Ok(ControlFlow::Break(true));
        }
        reader.seek(reader.at(), self.end);
        let Some(frame) = reader.frame()? else {
            return Err(unreadable("a frame does not read back"));
        };
        let laid = writer.laid(frame.payload(), &[])?;
        index.frame(laid, frame.payload(), &mut |_| {})?;
        Ok(ControlFlow::Continue(laid.1))
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Base
    fn region_call(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        held: &Rows,
        here: &(Arc<dyn lsm::File>, Seal),
        call: &Call,
    ) -> Result<u64, StorageError> {
        let mut spent = 0;
        for &base in call.stands.iter().flatten() {
            if let Some(stood) = held.stood.get(base).filter(|_| base < region.stood)
                && region.newest.get(&stood.row) != Some(&base)
            {
                spent += self.region_base(region, writer, held, here, base)?;
            }
        }
        #[cfg(feature = "counters")]
        {
            region.late += u64::from(call.spot.at >= region.from);
        }
        let body = Self::call_body(here, self.index.bound(&call.identity), call)?;
        let spot = writer.record(CODED, &body)?;
        region
            .index
            .take_coded(&call.id, &call.identity, &body, spot)?;
        Ok(spent + spot.weight)
    }

    /// docs/spec/storage/outbox.md, Kept, Compact
    fn region_item(
        &self,
        region: &mut Region,
        here: &(Arc<dyn lsm::File>, Seal),
        at: usize,
    ) -> Result<u64, StorageError> {
        let (identity, spot) = &region.items[at];
        let body = Self::read_at(here, *spot)?;
        let unpacked = unpacked(&body)?;
        let (_, items) = Item::read(&unpacked)?;
        let newest = self.index.rows.rows().map_or_default(|rows| {
            items
                .iter()
                .filter(|item| {
                    rows.items
                        .get(&item.key(identity))
                        .is_some_and(|held| (held.at, held.from) == (spot.at, spot.from))
                })
                .collect::<Vec<_>>()
        });
        let file = region.kept.file;
        let mut kept = Writer::new(
            self.shelves[file].as_ref(),
            region.shelved,
            self.sealing(Place::Kept(Self::kept(file))),
        );
        let from = kept.end();
        let mut payload = String::new();
        for item in newest {
            payload.clear();
            item.payload(identity, &mut payload)?;
            kept.plain(&mut |out| out.push_str(&payload))?;
        }
        kept.flush()?;
        region.shelved = kept.end();
        let identity = identity.clone();
        extend(
            &mut region.kept.runs,
            &identity,
            from,
            region.shelved - from,
        );
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Base
    fn region_base(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        held: &Rows,
        here: &(Arc<dyn lsm::File>, Seal),
        base: usize,
    ) -> Result<u64, StorageError> {
        region.laid[base] = true;
        let (row, body) = Self::based_body(here, held, base, &self.index.bound)?;
        let spot = writer.record(BASED, &body)?;
        region.newest.insert(row.clone(), base);
        region.index.take_based(row, spot);
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Renames
    fn region_renames(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        at: usize,
    ) -> Result<u64, StorageError> {
        let identity = &region.unbound[at];
        let bound = self.index.bound(identity);
        let pairs: Vec<(String, String)> = self
            .index
            .renamed
            .get(identity)
            .into_iter()
            .flatten()
            .filter_map(|from| bound.get(from).map(|to| (from.clone(), to.clone())))
            .collect();
        if pairs.is_empty() {
            return Ok(0);
        }
        let frame = Plain::Bound {
            identity: Cow::Borrowed(identity),
            pairs: Cow::Owned(pairs),
        };
        let spot = writer.written(&frame)?;
        region.index.take(frame, spot);
        Ok(spot.weight)
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Reserve
    fn region_zeros(
        &self,
        region: &mut Region,
        writer: &mut Writer<'_>,
        (file, form): &(Arc<dyn lsm::File>, Seal),
    ) -> Result<(), StorageError> {
        let end = writer.end();
        let other = self.files[1 - self.current].as_ref();
        zero(other, end + RESERVE as u64, RESERVE as u64).map_err(io)?;
        zero(other, end, RESERVE as u64).map_err(io)?;
        region.zeroed = end + 2 * RESERVE as u64;
        if let (Some(store), None) = (region.store, region.index.store) {
            let spot = writer.record(STORE, &store)?;
            region.index.store = Some(store);
            region.index.dead += spot.weight;
        }
        region.next = Next::Tail(Box::new(Reader::new(
            Arc::clone(file),
            form.clone(),
            region.from,
            self.end,
        )));
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    fn switch(&mut self, region: Region, (length, sum): (u64, u32)) {
        #[cfg(feature = "counters")]
        {
            self.tally.late += region.late;
        }
        let Region {
            mut index,
            moved,
            held,
            zeroed,
            kept,
            shelved,
            ..
        } = region;
        self.filled[kept.file] = self.filled[kept.file].max(shelved);
        if let Some((store, floor)) = self.index.floor {
            index.retire(store, floor);
        }
        self.behind = Behind::replaced(&self.index.kept);
        self.index = index;
        if held {
            self.index.rows.hold();
        } else {
            self.index.rows.shed();
        }
        self.current = 1 - self.current;
        self.shut = Shut::Open;
        if self.other.earlier() {
            self.other = Other::Plain;
        }
        self.epoch = self.next();
        self.region = (length, sum);
        self.end = FRAMES as u64 + length;
        (self.started, self.synced) = (self.end, FRAMES as u64);
        self.held = self.end.max(zeroed);
        if let Some(from) = moved {
            self.retire[from] = self.retire[from].unnamed();
        }
        self.named();
        self.durability = Durability::Unsynced { epoch: self.epoch };
    }

    /// docs/spec/storage/outbox.md, Compact
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unlaid(&mut self, region: &Region, error: StorageError) -> StorageError {
        self.forget(region);
        let file = self.files[1 - self.current].as_ref();
        match file.truncate(0).and_then(|()| file.sync()) {
            Ok(()) => {
                self.behind = Behind::Gone;
                error
            }
            Err(_) => indeterminate(),
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn abandon(&mut self) {
        match std::mem::take(&mut self.compaction) {
            Compaction::Region(region) if region.rekept => self.forget(&region),
            other => self.compaction = other,
        }
    }

    fn forget(&mut self, region: &Region) {
        if let Some(rows) = self.index.rows.rows_mut() {
            rows.saved = None;
        }
        if !region.held {
            self.index.rows = Looked::Unread;
        }
        if !self.index.kept.names(region.kept.file) {
            self.retire[region.kept.file] = Shelf::Retired;
        }
    }

    fn here(&self) -> (Arc<dyn lsm::File>, Seal) {
        (
            Arc::clone(&self.files[self.current]),
            self.sealing(Place::Calls(self.epoch)),
        )
    }

    fn read_at(
        (file, form): &(Arc<dyn lsm::File>, Seal),
        spot: Spot,
    ) -> Result<Vec<u8>, StorageError> {
        let (file, form) = (Arc::clone(file), form.clone());
        let (head, tail) = (HEAD, TAG);
        let mut reader = Reader::new(file, form, spot.at, spot.at.saturating_add(spot.length));
        let total = match reader.frame()? {
            Some(frame) if frame.length() == spot.length => frame.bytes.len(),
            _ => return Err(unreadable("a frame does not read back")),
        };
        let from = reader.start - total + head + spot.from;
        let mut bytes = reader.buffer;
        if reader.start - tail < from + spot.size {
            return Err(unreadable("a record lies past its frame"));
        }
        bytes.truncate(from + spot.size);
        bytes.drain(..from);
        Ok(bytes)
    }

    /// docs/spec/storage/outbox.md, Coded
    fn call_body(
        source: &(Arc<dyn lsm::File>, Seal),
        bound: &FxHashMap<String, String>,
        call: &Call,
    ) -> Result<Vec<u8>, StorageError> {
        let bytes = Self::read_at(source, call.spot)?;
        if bound.is_empty() {
            return Ok(bytes);
        }
        let mut called = Called::decode(&bytes)?;
        Ok(if called.rename(bound) {
            called.body()
        } else {
            bytes
        })
    }

    /// docs/spec/storage/outbox.md, Coded
    fn called(source: &(Arc<dyn lsm::File>, Seal), call: &Call) -> Result<Called, StorageError> {
        Called::decode(&Self::read_at(source, call.spot)?)
    }

    /// docs/spec/storage/outbox.md, Renames
    fn rebind(&mut self, kept: &Kept) -> Result<Option<(Kept, Vec<String>)>, StorageError> {
        let bound = &self.index.bound;
        let renamed = &self.index.renamed;
        let mut partitions: Vec<&str> = kept
            .runs
            .iter()
            .filter(|run| renamed.contains_key(&run.identity))
            .map(|run| run.identity.as_str())
            .collect();
        if bound.is_empty() || partitions.is_empty() {
            return Ok(None);
        }
        partitions.sort_unstable();
        partitions.dedup();
        if self.still() {
            let unbound = partitions.into_iter().map(str::to_owned).collect();
            return Ok(Some((kept.clone(), unbound)));
        }
        let source = Arc::clone(&self.shelves[kept.file]);
        let mut writer = Writer::new(
            source.as_ref(),
            self.filled[kept.file],
            self.sealing(Place::Kept(Self::kept(kept.file))),
        );
        let mut runs: Vec<Run> = kept
            .runs
            .iter()
            .filter(|run| !renamed.contains_key(&run.identity))
            .cloned()
            .collect();
        let mut unbound = Vec::new();
        for identity in partitions {
            let own = || kept.runs.iter().filter(move |run| run.identity == identity);
            let rewritten = Self::rewritten(
                Items::new(
                    Arc::clone(&source),
                    self.shelf(kept.file),
                    own().map(|run| (run.at, run.length)).collect(),
                    identity,
                ),
                self.index.bound(identity),
                &mut writer,
                &mut runs,
            )?;
            if !rewritten {
                runs.extend(own().cloned());
                unbound.push(identity.to_owned());
            }
        }
        writer.flush()?;
        source.order().map_err(io)?;
        self.filled[kept.file] = writer.end();
        sorted(&mut runs);
        Ok(Some((
            Kept {
                file: kept.file,
                runs,
            },
            unbound,
        )))
    }

    /// docs/spec/storage/outbox.md, Damaged
    fn rewritten(
        mut items: Items,
        bound: &FxHashMap<String, String>,
        writer: &mut Writer<'_>,
        runs: &mut Vec<Run>,
    ) -> Result<bool, StorageError> {
        let identity = items.identity.clone();
        let from = writer.end();
        let mut files = Vec::new();
        loop {
            let Ok(next) = items.next() else {
                writer.rewind(from);
                return Ok(false);
            };
            match next {
                None => break,
                Some(Keep::Row {
                    table,
                    id,
                    mut value,
                }) => {
                    rename(&mut value, bound);
                    writer.plain(&mut |out| {
                        row_payload(&identity, &table, &id, out, &mut |out| {
                            json::write(&value, out);
                        });
                    })?;
                }
                Some(Keep::Pair { table, from, to }) => {
                    writer.plain(&mut |out| pair_payload(&identity, &table, &from, &to, out))?;
                }
                Some(keep @ (Keep::Rejected { .. } | Keep::Job { .. })) => {
                    let (kind, id, mut value) = match keep {
                        Keep::Job { id, value } => ("job", id, value),
                        Keep::Rejected { id, value } => ("rejected", id, value),
                        _ => continue,
                    };
                    rename(&mut value, bound);
                    writer.plain(&mut |out| {
                        valued_payload((kind, &identity), &id, out, &mut |out| {
                            json::write(&value, out);
                        });
                    })?;
                }
                Some(Keep::Gone { table, id }) => {
                    writer.plain(&mut |out| gone_payload(&identity, &table, &id, out))?;
                }
                Some(Keep::Retracted { id }) => {
                    writer.plain(&mut |out| retracted_payload(&identity, &id, out))?;
                }
                Some(Keep::Framed { table, id, record }) => {
                    let (room, author, turn) = framed_of(&table, &id)?;
                    writer.plain(&mut |out| {
                        framed_payload(&identity, (&room, author, turn), record.as_deref(), out);
                    })?;
                }
                Some(Keep::Pushed { id, rooms }) => {
                    writer.plain(&mut |out| {
                        pushed_payload(&identity, &id, rooms.as_deref(), out);
                    })?;
                }
                Some(Keep::File { .. }) => {
                    let Ok((at, length)) = items.done() else {
                        writer.rewind(from);
                        return Ok(false);
                    };
                    extend(&mut files, &identity, at, length);
                }
            }
        }
        runs.append(&mut files);
        runs.extend(items.damaged.iter().map(|&(at, length)| Run {
            identity: identity.clone(),
            at,
            length,
        }));
        if writer.end() > from {
            runs.push(Run {
                identity,
                at: from,
                length: writer.end() - from,
            });
        }
        Ok(true)
    }

    pub fn kept_now(&self) -> &Kept {
        self.naming.as_ref().unwrap_or(&self.index.kept)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn pin(&mut self) -> Pinned {
        self.abandon();
        if let Some(still) = self.still.upgrade() {
            return Pinned(still);
        }
        let still = Arc::new(Still);
        self.still = Arc::downgrade(&still);
        Pinned(still)
    }

    fn still(&self) -> bool {
        self.still.strong_count() > 0
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn partitions(&mut self) -> Vec<String> {
        let mut partitions: Vec<String> = self
            .kept_now()
            .runs
            .iter()
            .map(|run| run.identity.clone())
            .collect();
        partitions.sort_unstable();
        partitions.dedup();
        partitions
    }

    pub fn items(&self, identity: &str) -> Option<Items> {
        let kept = self.kept_now();
        let runs: Vec<(u64, u64)> = kept
            .runs
            .iter()
            .filter(|run| run.identity == identity)
            .map(|run| (run.at, run.length))
            .collect();
        (!runs.is_empty()).then(|| {
            Items::new(
                Arc::clone(&self.shelves[kept.file]),
                self.shelf(kept.file),
                runs,
                identity,
            )
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn latest(&self, identity: &str) -> Result<Latest, StorageError> {
        let mut latest = Latest::default();
        let Some(mut items) = self.items(identity) else {
            return Ok(latest);
        };
        items.whole = false;
        while let Some(keep) = items.next()? {
            if let Some((table, id)) = keep.key() {
                let key = (table.to_owned(), id.to_owned());
                latest.insert(key, items.done()?.0);
            }
        }
        Ok(latest)
    }

    /// docs/spec/storage/outbox.md, Renames
    pub fn rename(&self, identity: &str, value: &mut Value) {
        rename(value, self.index.bound(identity));
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn keep_begin(&mut self) -> Result<(), StorageError> {
        self.stash = Stash::Idle;
        self.abandon();
        if self.naming.is_some() {
            self.append(&[])?;
        }
        self.tidy()?;
        if self.index.kept.runs.is_empty() {
            for (file, shelf) in self.retire.iter_mut().enumerate() {
                if !self.index.kept.names(file) {
                    *shelf = Shelf::Retired;
                }
            }
        }
        if self.retiring() {
            self.sync()?;
        }
        let file = self.index.kept.file;
        self.retire[file] = Shelf::Live;
        self.stash = Stash::Written(Vec::new());
        Ok(())
    }

    #[cfg(feature = "counters")]
    pub fn keep_rows(
        &mut self,
        identity: &str,
        table: &str,
        rows: &[(String, Object)],
    ) -> Result<(), StorageError> {
        let (file, mut writer) = self.kept_writer();
        let from = writer.end();
        for (id, value) in rows {
            writer.plain(&mut |out| {
                row_payload(identity, table, id, out, &mut |out| {
                    json::write_object(value, out);
                });
            })?;
        }
        writer.flush()?;
        let end = writer.end();
        self.filled[file] = end;
        self.stashed(identity, from, end - from);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn keep_pairs(
        &mut self,
        identity: &str,
        pairs: &[(String, String, String)],
    ) -> Result<(), StorageError> {
        let (file, mut writer) = self.kept_writer();
        let from = writer.end();
        for (table, id, to) in pairs {
            writer.plain(&mut |out| pair_payload(identity, table, id, to, out))?;
        }
        writer.flush()?;
        let end = writer.end();
        self.filled[file] = end;
        self.stashed(identity, from, end - from);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept
    fn kept_writer(&self) -> (usize, Writer<'_>) {
        let file = self.index.kept.file;
        let writer = Writer::new(
            self.shelves[file].as_ref(),
            self.filled[file],
            self.sealing(Place::Kept(Self::kept(file))),
        );
        (file, writer)
    }

    /// docs/spec/storage/outbox.md, Items, Kept
    pub fn keep_file(
        &mut self,
        identity: &str,
        file: &Filed<'_>,
        chunks: &mut dyn FnMut(&mut Vec<u8>) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let (into, mut writer) = self.kept_writer();
        let (from, _) = writer.plain(&mut |out| file.payload(identity, out))?;
        let mut chunk = std::mem::take(&mut writer.pieces.buffer);
        let mut size = 0;
        loop {
            let lead = chunk.len();
            chunk.resize(lead + HEAD, 0);
            let more = chunks(&mut chunk)?;
            if more && chunk.len() > lead + HEAD {
                let length = chunk.len() - lead - HEAD;
                size += length as u64;
                let at = writer.end() + lead as u64;
                let cipher = writer.sealing.cipher.as_ref();
                let nonce = cipher.nonce();
                let (head, payload) = chunk[lead..].split_at_mut(HEAD);
                head[..4].copy_from_slice(
                    &u32::try_from(length)
                        .map_err(|_| oversized())?
                        .to_be_bytes(),
                );
                head[4..].copy_from_slice(&nonce);
                let tag = cipher.seal(&writer.sealing.data(at), &nonce, payload);
                chunk.extend_from_slice(&tag);
            } else {
                chunk.truncate(lead);
            }
            writer.write(&chunk)?;
            chunk.clear();
            if !more {
                break;
            }
        }
        if size != file.size {
            return Err(StorageError::corrupt(
                "a kept file",
                "its bytes are not its size".to_owned(),
            ));
        }
        let end = writer.end();
        self.filled[into] = end;
        self.stashed(identity, from, end - from);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn keep_end(&mut self) -> Result<(), StorageError> {
        let mut runs = match std::mem::replace(&mut self.stash, Stash::Idle) {
            Stash::Written(runs) if !runs.is_empty() => runs,
            Stash::Idle | Stash::Written(_) | Stash::Ended { .. } => return Ok(()),
        };
        let file = self.index.kept.file;
        self.shelves[file].order().map_err(io)?;
        self.abandon();
        let before = self.index.kept.clone();
        let mut kept = before.clone();
        kept.runs.append(&mut runs);
        sorted(&mut kept.runs);
        self.naming = Some(kept);
        if let Err(error) = self.append(&[]) {
            self.naming = None;
            return Err(error);
        }
        self.stash = Stash::Ended { before };
        Ok(())
    }

    fn stashed(&mut self, identity: &str, at: u64, length: u64) {
        match &mut self.stash {
            Stash::Written(runs) => extend(runs, identity, at, length),
            Stash::Idle | Stash::Ended { .. } => {
                let mut runs = Vec::new();
                extend(&mut runs, identity, at, length);
                self.stash = Stash::Written(runs);
            }
        }
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn unkeep(&mut self) -> bool {
        match std::mem::replace(&mut self.stash, Stash::Idle) {
            Stash::Ended { before } => {
                self.abandon();
                self.naming = Some(before);
                true
            }
            Stash::Idle | Stash::Written(_) => false,
        }
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn shelve(&mut self, _pinned: &Pinned, identity: &str, restored: &[(u64, u64)]) {
        self.abandon();
        let kept = self.kept_now().clone();
        let mut restored = restored.to_vec();
        restored.sort_unstable();
        let mut runs = Vec::with_capacity(kept.runs.len());
        for run in kept.runs {
            if run.identity == identity {
                subtract(run, &restored, &mut runs);
            } else {
                runs.push(run);
            }
        }
        self.named += restored.len();
        self.naming = Some(Kept {
            file: kept.file,
            runs,
        });
    }

    /// docs/spec/storage/outbox.md, Compact
    fn reclaim(&mut self, kept: Kept) -> (Kept, Option<usize>) {
        let live: u64 = kept.runs.iter().map(|run| run.length).sum();
        let from = kept.file;
        if self.other.left()
            || self.still()
            || self.copied.names(1 - from)
            || self.behind.names(1 - from)
            || self.filled[from].saturating_sub(live) < live.max(RESERVE as u64)
        {
            return (kept, None);
        }
        if let Ok(moved) = self.move_runs(&kept) {
            (moved, Some(from))
        } else {
            self.retire[1 - from] = Shelf::Retired;
            (kept, None)
        }
    }

    /// docs/spec/storage/outbox.md, Frame, Damaged
    pub fn move_runs(&mut self, kept: &Kept) -> Result<Kept, StorageError> {
        let from = kept.file;
        let to = 1 - from;
        let mut runs = kept.runs.clone();
        sorted(&mut runs);
        let (source, target) = (
            Arc::clone(&self.shelves[from]),
            Arc::clone(&self.shelves[to]),
        );
        target.truncate(0).map_err(io)?;
        self.retire[to] = Shelf::Live;
        self.filled[to] = 0;
        let mut reader = Reader::new(Arc::clone(&source), self.shelf(from), 0, 0);
        let into = Self::kept(to);
        let mut writer = Writer::new(target.as_ref(), 0, self.sealing(Place::Kept(into)));
        let mut piece = Vec::new();
        let mut moved = Vec::with_capacity(runs.len());
        for partition in runs.chunk_by(|one, two| one.identity == two.identity) {
            copy(
                &mut reader,
                source.as_ref(),
                partition,
                &mut writer,
                into,
                &mut piece,
                &mut moved,
            )??;
        }
        writer.flush()?;
        target.order().map_err(io)?;
        self.filled[to] = writer.end();
        Ok(Kept {
            file: to,
            runs: moved,
        })
    }

    /// docs/spec/storage/outbox.md, Order, Compact
    pub fn sync(&mut self) -> Result<(), StorageError> {
        if self.durability.owes() {
            let faulted = cfg_select! {
                feature = "counters" => self.faulted().is_err(),
                _ => false,
            };
            if faulted || self.files[self.current].sync().is_err() {
                return Err(self.unsured(self.synced, self.end));
            }
            (self.started, self.synced) = (self.end, self.end);
        }
        self.fenced();
        self.empty(|file| file.sync());
        if let Stash::Ended { .. } = self.stash {
            self.stash = Stash::Idle;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Key
    fn empty(&mut self, durable: fn(&dyn lsm::File) -> Result<(), lsm::Error>) {
        for file in 0..self.retire.len() {
            if self.emptying(file) && self.shelves[file].truncate(0).is_ok() {
                self.retire[file] = Shelf::Live;
                self.filled[file] = 0;
            }
        }
        if !self.other.earlier() || matches!(self.compaction, Compaction::Region(_)) {
            return;
        }
        let file = 1 - self.current;
        let calls = self.files[file].as_ref();
        let emptied = calls
            .truncate(0)
            .and_then(|()| durable(calls))
            .and_then(|()| {
                self.shelves
                    .iter()
                    .zip(self.filled)
                    .filter(|&(_, filled)| filled == 0)
                    .try_for_each(|(shelf, _)| durable(shelf.as_ref()))
            });
        if emptied.is_ok() {
            self.other = Other::Plain;
            self.behind = Behind::Gone;
        }
    }

    /// docs/spec/storage/outbox.md, Compact
    fn emptying(&self, file: usize) -> bool {
        self.retire[file] == Shelf::Retired && !self.other.left() && !self.behind.names(file)
    }

    fn retiring(&self) -> bool {
        self.emptying(0) || self.emptying(1)
    }

    /// docs/spec/storage/outbox.md, Order; docs/spec/storage/durability.md, Barrier
    pub fn order(&mut self) -> Result<bool, StorageError> {
        let mut written = self.durability.owes();
        if written {
            self.files[self.current]
                .order()
                .map_err(|_| indeterminate())?;
            self.started = self.end;
        }
        self.durability = self.durability.ordered();
        self.copied = Copied::fenced(&self.index.kept);
        if self.other.earlier() || self.retiring() {
            written |= self.other.earlier();
            self.empty(|file| file.order());
        }
        Ok(written)
    }

    /// docs/spec/storage/durability.md, Asked
    pub fn log(&self) -> (Arc<dyn lsm::File>, u64, u64) {
        (Arc::clone(&self.files[self.current]), self.epoch, self.end)
    }

    /// docs/spec/storage/durability.md, Asked; docs/spec/storage/outbox.md, Synced
    pub fn fence_kept(&mut self, epoch: u64, end: u64) {
        self.durability = self.durability.fenced(epoch);
        if epoch == self.epoch {
            self.synced = self.synced.max(end);
        }
    }

    /// docs/spec/storage/maintenance.md, Fenced
    pub(crate) fn draining(&self) -> bool {
        matches!(&self.fencing, Handoff::Handed { done, .. } if done.get().is_none())
    }

    /// docs/spec/storage/outbox.md, Synced
    fn unkept(&self) -> bool {
        self.index.live() > 0 && !self.durability.kept()
    }

    /// docs/spec/storage/maintenance.md, Ordered
    pub fn piece(&mut self) -> Result<(), StorageError> {
        if let Compaction::Region(region) = &mut self.compaction
            && region.at > region.ordered
        {
            self.files[1 - self.current]
                .order()
                .map_err(|_| indeterminate())?;
            region.ordered = region.at;
        }
        if self.end.saturating_sub(self.started) >= lsm::STEP as u64 {
            self.files[self.current]
                .start(self.started, self.end - self.started)
                .map_err(|_| indeterminate())?;
            self.started = self.end;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Order
    pub(crate) fn owes(&self) -> bool {
        self.durability.owes() || self.other.earlier() || self.retiring()
    }

    fn fenced(&mut self) {
        self.durability = Durability::Synced;
        self.copied = Copied::fenced(&self.index.kept);
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn live(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.calls.iter().flatten().count())
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn holds(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.rows()?.at.contains_key(id))
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn carrying(&self, id: &str) -> bool {
        self.index
            .rows
            .rows()
            .is_some_and(|rows| rows.at.contains_key(id))
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn identity(&mut self, id: &str) -> Result<Option<String>, StorageError> {
        let rows = self.rows()?;
        Ok(rows
            .at
            .get(id)
            .and_then(|&index| rows.calls[index].as_ref())
            .map(|call| call.identity.clone()))
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub fn ids(&mut self, identity: &str) -> Result<Vec<String>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .filter(|call| call.identity == identity)
            .map(|call| call.id.clone())
            .collect())
    }

    /// docs/spec/storage/outbox.md, Parked
    pub fn put_back(&mut self, identity: &str) -> Result<Vec<(String, bool)>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .filter_map(|call| {
                let strayed = call.identity != identity;
                (!strayed || call.stance == Stance::Gated).then(|| (call.id.clone(), strayed))
            })
            .collect())
    }

    /// docs/spec/storage/outbox.md, Renames, Base
    pub fn read(&mut self, id: &str) -> Result<Option<Carried>, StorageError> {
        self.rows()?;
        let Some(rows) = self.index.rows.rows() else {
            return Ok(None);
        };
        let Some(call) = rows
            .at
            .get(id)
            .and_then(|&index| rows.calls[index].as_ref())
        else {
            return Ok(None);
        };
        let here = self.here();
        let mut called = Self::called(&here, call)?;
        called.whole(&mut |nth| Self::stood_whole(&here, rows, call, nth))?;
        called.rename(self.index.bound(&call.identity));
        Ok(Some(Carried {
            id: called.id,
            path: called.path,
            args: called.args,
            inserts: called.inserts,
            images: called.images,
            sealed: called.sealed,
            allocated: called.allocated,
            seals: called.seals,
            outcome: called.outcome,
        }))
    }
}

/// docs/spec/storage/outbox.md, Damaged
#[derive(Default)]
pub struct Restored {
    pub written: usize,
    pub damaged: usize,
}

impl Restored {
    /// docs/spec/storage/outbox.md, Damaged
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn report(&self) -> String {
        format!(
            "{} kept items cannot be read; they were preserved",
            self.damaged
        )
    }
}

/// docs/spec/storage/outbox.md, Call
pub struct Carried {
    pub id: String,
    pub path: String,
    pub args: Value,
    pub inserts: Vec<(String, String)>,
    /// docs/spec/storage/outbox.md, Images
    pub images: Vec<Image>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<Sealed>,
    /// docs/spec/storage/outbox.md, Coded; docs/spec/mutations/scheduler.yaml, Allocated
    pub allocated: Allocated,
    /// docs/spec/storage/outbox.md, Seals
    pub seals: Seals,
    /// docs/spec/storage/outbox.md, Coded
    pub outcome: Outcome,
}

/// docs/spec/storage/outbox.md, Coded
#[derive(Clone)]
pub enum Outcome {
    /// docs/spec/storage/outbox.md, Coded, Claim
    Run(Claim),
    /// docs/spec/storage/outbox.md, Call, Claim
    Answered(Receipt, Claim),
    /// docs/spec/storage/outbox.md, Forwarded
    Forwarded(Forward),
    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/tabs.yaml, Receipt
    Parked(Option<(String, String)>),
    /// docs/spec/storage/outbox.md, Parked; docs/spec/runtime/kernel.yaml, Gated
    Gated {
        receipt: Option<(String, String)>,
        /// docs/spec/runtime/kernel.yaml, Gated
        account: Option<(String, String)>,
    },
    /// docs/spec/storage/outbox.md, Refused
    Refused { code: String, failure: Value },
}

/// docs/spec/storage/outbox.md, Refused
#[must_use]
pub fn signed_in((issuer, subject): &(String, String)) -> String {
    format!("{}|{issuer}|{subject}", issuer.len())
}

/// docs/spec/storage/outbox.md, Claim
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim {
    pub root: [u8; 16],
    pub writer: [u8; 16],
    /// docs/spec/fields/ids.yaml, Owner
    pub key: Option<[u8; 32]>,
    pub counter: u64,
    /// docs/spec/mutations/admission.yaml, Clock
    pub clock: i64,
    pub minted: i64,
    /// docs/spec/storage/outbox.md, Claim
    pub time: i64,
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sealed {
    /// docs/spec/storage/outbox.md, Coded
    pub image: usize,
    pub field: String,
    pub reads: Vec<[u8; 32]>,
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
fn sealed_write(out: &mut value::Writer, sealed: &[Sealed]) {
    out.count(sealed.len());
    for each in sealed {
        out.count(each.image);
        out.str(&each.field);
        out.count(each.reads.len());
        for read in &each.reads {
            out.raw(read);
        }
    }
}

/// docs/spec/storage/outbox.md, Coded; docs/spec/fields/sealed.yaml, Image
fn sealed_read(input: &mut value::Reader<'_>) -> Result<Vec<Sealed>, value::Refusal> {
    (0..input.count()?)
        .map(|_| {
            Ok(Sealed {
                image: input.count()?,
                field: input.str()?,
                reads: (0..input.count()?)
                    .map(|_| input.array::<32>())
                    .collect::<Result<_, value::Refusal>>()?,
            })
        })
        .collect()
}

impl Carried {
    /// docs/spec/storage/outbox.md, Hidden
    #[must_use]
    pub fn tables(&self) -> BTreeSet<String> {
        let inserts = self.inserts.iter().map(|(table, _)| table);
        let images = self.images.iter().map(|image| match image {
            Image::Value { table, .. } | Image::Deleted { table, .. } => table,
        });
        inserts.chain(images).cloned().collect()
    }

    /// docs/spec/fields/sealed.yaml, Image; docs/spec/storage/outbox.md, Replay
    pub fn sealed_images(&self) -> Result<Vec<SealedImage>, StorageError> {
        self.sealed
            .iter()
            .map(|each| match self.images.get(each.image) {
                Some(Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                }) => match value.get(&each.field) {
                    Some(Value::Bytes(envelope)) => Ok(SealedImage {
                        table: table.clone(),
                        row: row_id.clone(),
                        field: each.field.clone(),
                        reads: each.reads.clone(),
                        envelope: envelope.clone(),
                    }),
                    _ => Err(uncoded()),
                },
                _ => Err(uncoded()),
            })
            .collect()
    }
}

impl Outcome {
    /// docs/spec/storage/outbox.md, Coded, Parked
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(crate) const fn waiting(&self) -> Option<&(String, String)> {
        match self {
            Outcome::Parked(receipt)
            | Outcome::Gated { receipt, .. }
            | Outcome::Forwarded(Forward { receipt, .. }) => receipt.as_ref(),
            Outcome::Run(_) | Outcome::Answered(..) | Outcome::Refused { .. } => None,
        }
    }

    fn write(&self, out: &mut value::Writer) {
        match self {
            Outcome::Run(claim) => {
                out.u64(0);
                claim.write(out);
            }
            Outcome::Answered(receipt, claim) => {
                out.u64(1);
                claim.write(out);
                out.str(&receipt.owner);
                out.str(&receipt.mutation);
                receipt.result.write(out);
            }
            Outcome::Parked(receipt) | Outcome::Gated { receipt, .. } => {
                let gated = matches!(self, Self::Gated { .. });
                out.u64(match (gated, receipt.is_some()) {
                    (false, false) => 4,
                    (false, true) => 5,
                    (true, false) => 6,
                    (true, true) => 7,
                });
                if let Some((mutation, owner)) = receipt {
                    out.str(mutation);
                    out.str(owner);
                }
                if let Self::Gated { account, .. } = self {
                    out.option(account.as_ref(), &mut |out, (issuer, subject)| {
                        out.str(issuer);
                        out.str(subject);
                    });
                }
            }
            Outcome::Refused { code, failure } => {
                out.u64(8);
                out.str(code);
                failure.write(out);
            }
            Outcome::Forwarded(forward) => {
                out.u64(if forward.receipt.is_some() { 3 } else { 2 });
                out.raw(&forward.replica.id);
                out.option(forward.replica.key.as_ref(), &mut |out, key| out.raw(key));
                if let Some((mutation, owner)) = &forward.receipt {
                    out.str(mutation);
                    out.str(owner);
                }
            }
        }
    }
}

impl Claim {
    fn write(&self, out: &mut value::Writer) {
        out.raw(&self.root);
        out.raw(&self.writer);
        out.option(self.key.as_ref(), &mut |out, key| out.raw(key));
        out.u64(self.counter);
        out.i64(self.clock);
        out.i64(self.minted);
        out.i64(self.time);
    }

    fn read(input: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            root: input.array()?,
            writer: input.array()?,
            key: input.option(&mut |input| input.array())?,
            counter: input.u64()?,
            clock: input.i64()?,
            minted: input.i64()?,
            time: input.i64()?,
        })
    }
}

/// docs/spec/storage/outbox.md, Frame, Records, Coded
#[cfg(feature = "counters")]
#[derive(Default, Debug)]
pub struct Anatomy {
    pub file: u64,
    pub frames: u64,
    pub sealing: u64,
    pub heads: u64,
    pub kinds: std::collections::BTreeMap<u8, u64>,
    pub calls: u64,
    pub batched: u64,
    pub live: u64,
    pub dead: u64,
    pub parts: std::collections::BTreeMap<&'static str, u64>,
}

/// docs/spec/storage/outbox.md, Live
#[cfg(feature = "counters")]
enum Journal {
    Off,
    On(Changed),
}

/// docs/spec/storage/outbox.md, Live, Renames
#[cfg(feature = "counters")]
#[derive(Default)]
pub struct Changed {
    pub calls: std::collections::BTreeSet<String>,
    /// docs/spec/storage/outbox.md, Live, Renames
    pub renamed: Vec<(String, String, String)>,
}

#[cfg(feature = "counters")]
impl Changed {
    fn take(&mut self, taken: Taken<'_>) {
        match taken {
            Taken::Call { id, .. } => {
                self.calls.insert(id.to_owned());
            }
            Taken::Settled(frames) => self.calls.extend(Frame::settled(frames).map(str::to_owned)),
            Taken::Bound(identity, pairs) => self.renamed.extend(
                pairs
                    .iter()
                    .map(|(from, to)| (identity.to_owned(), from.clone(), to.clone())),
            ),
            Taken::Based(..)
            | Taken::Store(_)
            | Taken::Batch(_)
            | Taken::Item(_)
            | Taken::Kept(_) => {}
        }
    }
}

/// docs/spec/storage/outbox.md, Live
#[cfg(feature = "counters")]
pub struct Queued {
    pub id: String,
    pub partition: String,
    pub path: String,
    pub args: Value,
    pub inserts: Vec<(String, String)>,
    pub answered: bool,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub gated: Option<Option<(String, String)>>,
}

#[cfg(feature = "counters")]
impl Anatomy {
    fn coded(&mut self, body: &[u8]) -> Result<(), value::Refusal> {
        let mut input = value::Reader::new(body);
        let mut left = body.len();
        let mut took = |parts: &mut std::collections::BTreeMap<&'static str, u64>,
                        part,
                        input: &value::Reader<'_>| {
            let rest = input.rest().len();
            *parts.entry(part).or_default() += (left - rest) as u64;
            left = rest;
        };
        let parts = &mut self.parts;
        id_read(&mut input)?;
        took(parts, "id", &input);
        input.str()?;
        took(parts, "identity", &input);
        input.str()?;
        took(parts, "path", &input);
        Value::skip(&mut input)?;
        took(parts, "args", &input);
        for _ in 0..input.count()? {
            input.str()?;
            input.id()?;
        }
        took(parts, "inserts", &input);
        for _ in 0..input.count()? {
            let kind = input.tag(4)?;
            input.str()?;
            input.id()?;
            took(parts, "image heads", &input);
            if kind == 0 {
                continue;
            }
            input.f64()?;
            if kind == 2 {
                input.id()?;
            }
            took(parts, "image heads", &input);
            Value::skip(&mut input)?;
            took(parts, "image fields", &input);
            if kind >= 2 {
                for _ in 0..input.count()? {
                    input.str()?;
                }
                took(parts, "image heads", &input);
            }
        }
        sealed_read(&mut input)?;
        took(parts, "sealed", &input);
        Allocated::read(&mut input)?;
        took(parts, "allocated", &input);
        Seals::read(&mut input)?;
        took(parts, "seals", &input);
        if input.tag(8)? <= 1 {
            took(parts, "outcome", &input);
            input.array::<16>()?;
            took(parts, "claim root", &input);
            input.array::<16>()?;
            took(parts, "claim writer", &input);
            input.option(&mut |input| input.array::<32>())?;
            took(parts, "claim key", &input);
            input.u64()?;
            input.i64()?;
            input.i64()?;
            took(parts, "claim counts", &input);
            input.i64()?;
            took(parts, "claim time", &input);
        }
        took(parts, "outcome", &input);
        Ok(())
    }
}

/// docs/spec/storage/outbox.md, Forwarded; docs/spec/mutations/online.yaml, Offline
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forward {
    /// docs/spec/storage/outbox.md, Named, Twice
    pub replica: crate::Replica,
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub receipt: Option<(String, String)>,
}

fn extend(runs: &mut Vec<Run>, identity: &str, at: u64, length: u64) {
    if length == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.identity == identity
        && last.at + last.length == at
    {
        last.length += length;
        return;
    }
    runs.push(Run {
        identity: identity.to_owned(),
        at,
        length,
    });
}

/// docs/spec/storage/outbox.md, Damaged
fn sorted(runs: &mut [Run]) {
    runs.sort_unstable_by(|one, two| (&one.identity, one.at).cmp(&(&two.identity, two.at)));
}

/// docs/spec/storage/outbox.md, Frame, Damaged
fn copy(
    reader: &mut Reader,
    source: &dyn lsm::File,
    runs: &[Run],
    writer: &mut Writer<'_>,
    into: u8,
    piece: &mut Vec<u8>,
    moved: &mut Vec<Run>,
) -> Result<Result<(), StorageError>, StorageError> {
    let (lead, around) = (HEAD, AROUND);
    for run in runs {
        let begin = writer.end();
        reader.seek(run.at, run.at + run.length);
        while reader.at() < reader.limit {
            let at = reader.at();
            match reader.frame() {
                Ok(Some(frame)) => {
                    writer.laid(frame.payload(), &[])?;
                    continue;
                }
                Ok(None) => {}
                Err(error) => return Ok(Err(error)),
            }
            let held = match reader.pass() {
                Ok(held) => held,
                Err(error) => return Ok(Err(error)),
            };
            if !held {
                reader.end_run();
            }
            let length = usize::try_from(reader.at() - at).unwrap_or(usize::MAX);
            let mut carried = Vec::with_capacity(1);
            if held {
                carried.push((at + lead as u64, length - around));
            } else {
                let mut done = 0;
                while done < length {
                    let take = (length - done).min(PIECE);
                    carried.push((at + done as u64, take));
                    done += take;
                }
            }
            for (from, length) in carried {
                if let Err(error) = writer.carried(into, source, from, length, piece)? {
                    return Ok(Err(error));
                }
            }
        }
        writer.flush()?;
        extend(moved, &run.identity, begin, writer.end() - begin);
    }
    Ok(Ok(()))
}

fn subtract(run: Run, restored: &[(u64, u64)], out: &mut Vec<Run>) {
    let end = run.at + run.length;
    let first = restored.partition_point(|&(at, _)| at < run.at);
    let mut cursor = run.at;
    for &(at, length) in restored[first..].iter().take_while(|&&(at, _)| at < end) {
        if at > cursor {
            out.push(Run {
                identity: run.identity.clone(),
                at: cursor,
                length: at - cursor,
            });
        }
        cursor = cursor.max(at + length);
    }
    if cursor < end {
        out.push(Run {
            identity: run.identity,
            at: cursor,
            length: end - cursor,
        });
    }
}

/// docs/spec/storage/outbox.md, Batch, Append
struct Batched<'a> {
    store: [u8; 16],
    sequence: u64,
    synced: u64,
    packed: &'a [u8],
}

enum Piece<'a> {
    Head([u8; RECORD]),
    Fixed([u8; 16]),
    Bytes(&'a [u8]),
}

impl Piece<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Head(bytes) => bytes,
            Self::Fixed(bytes) => bytes,
            Self::Bytes(bytes) => bytes,
        }
    }
}

struct Staged<'a> {
    text: String,
    pieces: Vec<(usize, Piece<'a>)>,
    records: Vec<(usize, usize, Taken<'a>)>,
    open: Option<(usize, usize, usize, Taken<'a>)>,
    spliced: usize,
}

impl<'a> Staged<'a> {
    fn new(
        count: usize,
        mut pieces: Vec<(usize, Piece<'a>)>,
        mut records: Vec<(usize, usize, Taken<'a>)>,
    ) -> Self {
        pieces.reserve(2 * count);
        records.reserve(count);
        Self {
            text: String::new(),
            pieces,
            records,
            open: None,
            spliced: 0,
        }
    }

    fn begin(&mut self, kind: u8, taken: Taken<'a>) -> Result<(), StorageError> {
        self.end()?;
        let at = self.text.len();
        self.piece(Piece::Head([kind, 0, 0, 0, 0]));
        self.open = Some((self.pieces.len() - 1, at, self.spliced, taken));
        Ok(())
    }

    fn piece(&mut self, piece: Piece<'a>) {
        self.spliced += piece.bytes().len();
        self.pieces.push((self.text.len(), piece));
    }

    fn end(&mut self) -> Result<(), StorageError> {
        let Some((head, at, spliced, taken)) = self.open.take() else {
            return Ok(());
        };
        let size = self.text.len() - at + self.spliced - spliced;
        let length = u32::try_from(size).map_err(|_| oversized())?;
        if let Some((_, Piece::Head(bytes))) = self.pieces.get_mut(head) {
            bytes[1..].copy_from_slice(&length.to_be_bytes());
        }
        self.records.push((at + spliced, size, taken));
        Ok(())
    }

    fn lay(mut self, writer: &mut Writer<'_>) -> Result<Lay<'a>, StorageError> {
        self.end()?;
        let (at, length) = if self.records.is_empty() {
            (0, 0)
        } else {
            writer.laid(self.text.as_bytes(), &self.pieces)?
        };
        Ok(Lay {
            at,
            length,
            records: self.records,
            pieces: self.pieces,
        })
    }
}

/// docs/spec/storage/segments.md, Staged
fn spare<T, U>(mut buffer: Vec<T>) -> Vec<U> {
    lsm::keep(&mut buffer);
    buffer.into_iter().filter_map(|_| None).collect()
}

struct Lay<'a> {
    at: u64,
    length: u64,
    records: Vec<(usize, usize, Taken<'a>)>,
    pieces: Vec<(usize, Piece<'a>)>,
}

impl Lay<'_> {
    const fn spot(&self, (from, size): (usize, usize)) -> Spot {
        let weight = if self.records.len() == 1 {
            self.length
        } else {
            (RECORD + size) as u64
        };
        Spot {
            at: self.at,
            length: self.length,
            from,
            size,
            weight,
        }
    }

    fn rest(&self) -> u64 {
        let weights: u64 = self
            .records
            .iter()
            .map(|&(from, size, _)| self.spot((from, size)).weight)
            .sum();
        self.length.saturating_sub(weights)
    }
}

#[derive(Clone, Copy)]
enum Taken<'a> {
    Call {
        id: &'a str,
        identity: &'a str,
        body: &'a [u8],
    },
    Based(&'a str, &'a [u8]),
    Settled(&'a [Frame]),
    Bound(&'a str, &'a [(String, String)]),
    Store([u8; 16]),
    Batch(u64),
    Item(&'a [u8]),
    Kept(&'a Kept),
}

/// docs/spec/storage/outbox.md, Chained
pub(crate) fn resolve<'a>(names: &'a FxHashMap<String, String>, id: &'a str) -> &'a str {
    let mut current = id;
    for _ in 0..names.len() {
        match names.get(current) {
            Some(next) => current = next,
            None => break,
        }
    }
    current
}

/// docs/spec/storage/outbox.md, Chained
/// docs/spec/storage/outbox.md, Renames
static UNBOUND: FxHashMap<String, String> = FxHashMap::with_hasher(rustc_hash::FxBuildHasher);

pub(crate) fn rename(value: &mut Value, names: &FxHashMap<String, String>) {
    renamed(value, names);
}

fn renamed(value: &mut Value, names: &FxHashMap<String, String>) -> bool {
    match value {
        Value::String(text) => renamed_id(text, names),
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |reached, item| renamed(item, names) | reached),
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |reached, field| renamed(field, names) | reached),
        _ => false,
    }
}

fn renamed_id(id: &mut String, names: &FxHashMap<String, String>) -> bool {
    let current = resolve(names, id);
    if current == id.as_str() {
        return false;
    }
    *id = current.to_owned();
    true
}
