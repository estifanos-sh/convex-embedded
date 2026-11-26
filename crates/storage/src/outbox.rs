//! The outbox: every replicated write the deployment has not answered, as the plain Convex call
//! it was, in a format frozen for good (docs/spec/storage/outbox.md, Frozen). It lives in files
//! beside the store's pool and never in the engine, so no change to the store's layout, the
//! engine's files, the wire or the pack can make it unreadable: a version that cannot read the
//! store reads its outbox, resets the store and replays each call. Only this module reads or
//! writes the format, and it reads nothing of the store. It is the store's outbox of unsent
//! writes, not the core's queue of answers (`crates/kernel/src/outbox.rs`).
//!
//! A file of calls is two headers, then frames. The header names the format's version, the file's
//! epoch, the outbox's id and the region of frames a compaction wrote; the frames after the region
//! are appends, each one AES-256-GCM message under the store's key, read until the first whose tag
//! does not hold (docs/spec/storage/outbox.md, Key). The current file is the one with the highest
//! epoch whose header and region hold. What an emptying keeps lies in the two kept files, reached
//! only through the kept index the current file holds, so an open reads none of it. Each commit's
//! batch of the store's engine rides in the frame of the calls it committed, so the outbox is the
//! store's log too (docs/spec/storage/outbox.md, Batch). A file of an earlier format is read as it
//! lies and written again in this one once the store opened (docs/spec/storage/outbox.md,
//! Version).

use std::borrow::Cow;
use std::sync::Arc;

use lsm::{Cipher, Data, Kind, NONCE, TAG};
use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value};

use crate::error::StorageError;
use crate::json;
use crate::push::Image;

/// The format's version this build writes.
const VERSION: u8 = 9;
/// docs/spec/storage/outbox.md, Version: the sealed format before it, each frame one JSON record.
const SEALED: u8 = 8;
/// docs/spec/storage/outbox.md, Version: the summed formats before it, read and written again as
/// this one.
const SUMMED: [u8; 2] = [6, 7];
/// docs/spec/storage/outbox.md, Records: the kinds of record a frame of this format holds.
const CALL: u8 = 1;
const BASE: u8 = 2;
const SETTLED: u8 = 3;
const BOUND: u8 = 4;
const KEPT: u8 = 5;
const FRAMED: u8 = 6;
/// The first kind a version that does not know it passes over.
const PRIVATE: u8 = 0x80;
/// The store a file's batches after it are of (docs/spec/storage/outbox.md, Batch).
const STORE: u8 = 0x80;
const BATCH: u8 = 0x81;
/// A record's kind and length, before its body.
const RECORD: usize = 5;
const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// A header of every format: magic, version, three zero bytes, epoch, region length, region
/// checksum, header checksum.
const HEADER: usize = 36;
/// A header of this format: [`HEADER`], then the outbox's id, the copy's nonce and its tag.
const SEALED_HEADER: usize = HEADER + 16 + NONCE + TAG;
/// docs/spec/storage/outbox.md, Version
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const COPY: usize = 16 * 1024;
/// Where a file of this format's frames begin.
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const FRAMES: usize = COPY + SEALED_HEADER;
/// A sealed frame's length and nonce, before its payload.
const HEAD: usize = 4 + NONCE;
/// The bytes a sealed frame spans beside its payload.
const AROUND: usize = HEAD + TAG;
/// Bytes of zeros the current file holds past its last frame, so an append grows no file
/// (docs/spec/storage/maintenance.md, Growth): one WebAssembly page, bounding what an open reads
/// past the frames and the dead bytes a compaction waits for.
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const RESERVE: usize = 64 * 1024;
/// The bytes one read or write of an outbox file takes, unless one frame is longer.
const PIECE: usize = 64 * 1024;

/// What a sealed unit of the outbox is, after the kind and the id in its additional data.
#[derive(Clone, Copy)]
enum Place {
    /// A frame of the file of calls of this epoch.
    Calls(u64),
    /// A frame of this kept file.
    Kept(u8),
    /// A frame a move carried into this kept file that did not read where it lay
    /// (docs/spec/storage/outbox.md, Damaged).
    Carried(u8),
}

/// The outbox's key and id, and the file a unit lies in: what each frame is sealed and opened
/// under (docs/spec/storage/outbox.md, Frame).
#[derive(Clone)]
struct Sealing {
    cipher: Arc<Cipher>,
    id: [u8; 16],
    place: Place,
}

impl Sealing {
    fn data(&self, at: u64) -> Data {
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

/// How a file's frames are laid.
#[derive(Clone)]
enum Form {
    /// Formats 6 and 7: each payload after its length and checksum.
    Summed,
    /// This format: each payload after its length and nonce, sealed, its tag after it.
    Sealed(Sealing),
}

impl Form {
    const fn head(&self) -> usize {
        match self {
            Self::Summed => 8,
            Self::Sealed(_) => HEAD,
        }
    }

    const fn tail(&self) -> usize {
        match self {
            Self::Summed => 0,
            Self::Sealed(_) => TAG,
        }
    }
}

/// A frame read: where it lies, its bytes as the file holds them, its payload opened.
struct Laid<'a> {
    at: u64,
    bytes: &'a [u8],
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

/// The names of the files beside the store at `path`, as every host opens them: the two files of
/// calls, then the two kept files.
#[must_use]
pub(crate) fn names(path: &str) -> [String; 4] {
    [
        format!("{path}-outbox-0"),
        format!("{path}-outbox-1"),
        format!("{path}-outbox-kept-0"),
        format!("{path}-outbox-kept-1"),
    ]
}

/// The checksum the format names: the low 32 bits of XXH64, seed 0. It is the engine's today,
/// and the format keeps it whatever the engine's becomes.
/// Whether a file of `version` is sealed, its header and frames under the store's key.
const fn seals(version: u8) -> bool {
    version >= SEALED
}

fn checksum(bytes: &[u8]) -> u32 {
    lsm::checksum(bytes)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unreadable(detail: &str) -> StorageError {
    StorageError::Outbox(format!(
        "the outbox cannot be read: {detail}; it was preserved"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn oversized() -> StorageError {
    StorageError::Outbox("a frame is past the 4 GiB a frame's length holds".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn io(error: lsm::Error) -> StorageError {
    StorageError::Engine(match error {
        lsm::Error::Corrupt { what, detail } => lsm::Error::Io {
            file: what.to_owned(),
            detail,
        },
        other => other,
    })
}

/// docs/spec/storage/outbox.md, Batch: an open whose current file's frames end at a read that
/// failed, or that left a file of calls which may hold later batches.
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

/// docs/spec/storage/outbox.md, Left: an open that can lay nothing without writing over a file of
/// calls a read of which failed.
#[cold]
#[optimize(size)]
#[inline(never)]
fn unrenewed() -> StorageError {
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: "a read of each file of calls fails, or of one beside a file of an earlier format"
            .to_owned(),
    })
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unupgraded() -> StorageError {
    StorageError::Invariant("a write before the outbox's upgrade ran".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn indeterminate() -> StorageError {
    crate::keyspace::engine(lsm::Error::Indeterminate)
}

/// docs/spec/storage/outbox.md, Key: an upgrade that fails refuses the open `EMBEDDED_STORAGE`,
/// whatever failed, where no commit is in doubt.
#[cold]
#[optimize(size)]
#[inline(never)]
fn aborted(error: StorageError) -> StorageError {
    if error.code() == "EMBEDDED_STORAGE" {
        return error;
    }
    StorageError::Engine(lsm::Error::Io {
        file: "outbox".to_owned(),
        detail: format!("its upgrade failed: {error}"),
    })
}

/// One record the store stages for the outbox.
#[derive(Clone)]
pub(crate) enum Frame {
    /// A replicated write the store committed: its mutation id, the identity partition it was
    /// written in, the function's path, its arguments as Convex JSON, the ids of the rows its
    /// run inserted, by table, in order, and the plain values its run left in each row it wrote,
    /// whole, as the outbox holds them (docs/spec/storage/outbox.md, Images).
    Call {
        id: String,
        identity: String,
        path: String,
        args: String,
        inserts: Vec<(String, String)>,
        images: Vec<Image>,
        receipt: Option<Receipt>,
    },
    /// Writes the deployment answered, or that left the store unsent: none is replayed again.
    Settled(Vec<String>),
    /// Renames bound in `identity`'s partition (docs/spec/storage/outbox.md, Renames).
    Bound {
        identity: String,
        pairs: Vec<(String, String)>,
    },
    /// The identity call `id`'s frame took on a peer link (docs/spec/storage/outbox.md, Framed).
    Framed { id: String, framing: Framing },
}

/// docs/spec/storage/outbox.md, Framed: the member that signed a call's frame, the frame's
/// number, the stamp it took (L), the line and root of the replica that wrote it, and its chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Framing {
    pub writer: u32,
    pub frame: u64,
    pub stamp: u64,
    pub line: [u8; 16],
    pub root: [u8; 16],
    pub chain: [u8; 8],
}

impl Framing {
    /// The body of call `id`'s framed record: the id's length and bytes, then each field, its
    /// numbers big-endian.
    fn body(&self, id: &str) -> Result<Vec<u8>, StorageError> {
        let length = u32::try_from(id.len()).map_err(|_| oversized())?;
        let mut out = Vec::with_capacity(4 + id.len() + 4 + 16 + 40);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(id.as_bytes());
        out.extend_from_slice(&self.writer.to_be_bytes());
        out.extend_from_slice(&self.frame.to_be_bytes());
        out.extend_from_slice(&self.stamp.to_be_bytes());
        out.extend_from_slice(&self.line);
        out.extend_from_slice(&self.root);
        out.extend_from_slice(&self.chain);
        Ok(out)
    }

    fn decode(body: &[u8]) -> Result<(String, Self), StorageError> {
        let shape = || {
            unreadable("a framed record is not its id, writer, frame, stamp, line, root and chain")
        };
        let (length, rest) = body.split_first_chunk::<4>().ok_or_else(shape)?;
        let length = u32::from_be_bytes(*length) as usize;
        let (id, rest) = rest.split_at_checked(length).ok_or_else(shape)?;
        let id = std::str::from_utf8(id).map_err(|_| shape())?.to_owned();
        let (writer, rest) = rest.split_first_chunk::<4>().ok_or_else(shape)?;
        let (frame, rest) = rest.split_first_chunk::<8>().ok_or_else(shape)?;
        let (stamp, rest) = rest.split_first_chunk::<8>().ok_or_else(shape)?;
        let (line, rest) = rest.split_first_chunk::<16>().ok_or_else(shape)?;
        let (root, rest) = rest.split_first_chunk::<16>().ok_or_else(shape)?;
        let chain: [u8; 8] = rest.try_into().map_err(|_| shape())?;
        Ok((
            id,
            Self {
                writer: u32::from_be_bytes(*writer),
                frame: u64::from_be_bytes(*frame),
                stamp: u64::from_be_bytes(*stamp),
                line: *line,
                root: *root,
                chain,
            },
        ))
    }
}

/// One record of a frame's payload (docs/spec/storage/outbox.md, Records).
enum Record<'a> {
    Written(Written<'a>),
    Framed(String, Framing),
    Store([u8; 16]),
    Batch {
        sequence: u64,
        synced: u64,
        ops: &'a [u8],
    },
}

/// Each record of `payload`, with where its body begins in the payload and its length. A payload
/// of a format before this one is one JSON record, as is one beginning with its brace; a record
/// of a kind past [`PRIVATE`] this version does not know is passed over, and one below it refused.
fn records(payload: &[u8]) -> Result<Vec<(Record<'_>, usize, usize)>, StorageError> {
    if payload.first() == Some(&b'{') {
        return Ok(vec![(
            Record::Written(Written::decode(payload)?),
            0,
            payload.len(),
        )]);
    }
    let mut out = Vec::new();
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
            CALL..=KEPT => {
                let written = Written::decode(body)?;
                if written.kind() != kind {
                    return Err(unreadable("a record's body is of another kind"));
                }
                Record::Written(written)
            }
            FRAMED => {
                let (id, framing) = Framing::decode(body)?;
                Record::Framed(id, framing)
            }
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
    Ok(out)
}

/// Where a record lies: its frame's place and length, where its body begins in the frame's
/// payload and its length, and the bytes it weighs, its whole frame when it is the frame's one.
#[derive(Clone, Copy)]
struct Spot {
    at: u64,
    length: u64,
    from: usize,
    size: usize,
    weight: u64,
}

/// The receipt a call's client awaits (docs/spec/runtime/tabs.yaml, Receipt): the client, its
/// mutation id, and the value the run returned, as Convex JSON.
#[derive(Clone)]
pub(crate) struct Receipt {
    pub(crate) owner: String,
    pub(crate) mutation: String,
    pub(crate) result: String,
}

impl Receipt {
    fn payload(&self, out: &mut String) {
        out.push_str(",\"receipt\":[");
        json::write_text(&self.owner, out);
        out.push(',');
        json::write_text(&self.mutation, out);
        out.push(',');
        out.push_str(&self.result);
        out.push(']');
    }
}

/// The row a base or an image is of: its partition, table and id as the frame names them.
pub(crate) type Row = (String, String, String);

#[derive(Clone)]
struct Run {
    identity: String,
    at: u64,
    length: u64,
}

/// docs/spec/storage/outbox.md, Shelved: the runs of kept file `file`, and those `left` of format
/// 6 or 7 in the other.
#[derive(Clone, Default)]
struct Kept {
    file: usize,
    runs: Vec<Run>,
    left: Vec<Run>,
}

impl Kept {
    /// Whether the index names any byte of kept file `file`.
    const fn names(&self, file: usize) -> bool {
        if file == self.file {
            !self.runs.is_empty()
        } else {
            !self.left.is_empty()
        }
    }

    const fn any(&self) -> bool {
        !self.runs.is_empty() || !self.left.is_empty()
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

enum Written<'a> {
    /// A call, its `images` the JSON text of its rows: `[table, id]` for a row it deleted, else
    /// `[table, id, creationTime, set, unset]`, the row's base with the fields `unset` names
    /// removed and those `set` holds set; its `receipt` the JSON text `[owner, mutation, result]`.
    Call {
        id: Cow<'a, str>,
        identity: Cow<'a, str>,
        path: Cow<'a, str>,
        args: Cow<'a, str>,
        inserts: Cow<'a, [(String, String)]>,
        images: Cow<'a, str>,
        receipt: Option<Cow<'a, str>>,
    },
    /// A row's base, the plain values a call's run left in it: each later image of the row in
    /// its partition is what its write changed against it.
    Base {
        identity: Cow<'a, str>,
        table: Cow<'a, str>,
        row: Cow<'a, str>,
        value: Object,
    },
    Settled(Cow<'a, [String]>),
    Bound {
        identity: Cow<'a, str>,
        pairs: Cow<'a, [(String, String)]>,
    },
    Kept(Cow<'a, Kept>),
}

impl Written<'_> {
    const fn kind(&self) -> u8 {
        match self {
            Self::Call { .. } => CALL,
            Self::Base { .. } => BASE,
            Self::Settled(_) => SETTLED,
            Self::Bound { .. } => BOUND,
            Self::Kept(_) => KEPT,
        }
    }

    /// The record's JSON text in `out`, a call's arguments and images left at the places it
    /// answers.
    fn payload(&self, out: &mut String) -> [(usize, &[u8]); 2] {
        match self {
            Self::Call {
                id,
                identity,
                path,
                args,
                inserts,
                images,
                receipt,
            } => {
                call_head(id, identity, path, out);
                let at_args = out.len();
                call_inserts(inserts, out);
                let at_images = out.len();
                if let Some(receipt) = receipt {
                    out.push_str(",\"receipt\":");
                    out.push_str(receipt);
                }
                out.push('}');
                return [(at_args, args.as_bytes()), (at_images, images.as_bytes())];
            }
            Self::Base {
                identity,
                table,
                row,
                value,
            } => base_payload(identity, table, row, value, out),
            Self::Settled(ids) => {
                out.push_str("{\"settled\":[");
                for (index, id) in ids.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    json::write_text(id, out);
                }
                out.push_str("]}");
            }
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
                if !kept.left.is_empty() {
                    out.push_str(",\"left\":");
                    runs_payload(&kept.left, out);
                }
                out.push('}');
            }
        }
        [(0, &[]), (0, &[])]
    }

    fn decode(payload: &[u8]) -> Result<Written<'_>, StorageError> {
        let text = std::str::from_utf8(payload).map_err(|_| unreadable("a frame is not UTF-8"))?;
        let fields = json::object(text).map_err(|_| unreadable("a frame is not a JSON object"))?;
        let field = |name: &str| fields.get(name).copied().map(json::Raw::get);
        let required = |name: &str| field(name).ok_or_else(|| unreadable("a frame lacks a field"));
        if let Some(id) = field("call") {
            return Ok(Written::Call {
                id: Cow::Owned(string(id)?),
                identity: Cow::Owned(string(required("identity")?)?),
                path: Cow::Owned(string(required("path")?)?),
                args: Cow::Borrowed(required("args")?),
                inserts: Cow::Owned(pairs_decode(required("inserts")?)?),
                images: Cow::Borrowed(required("images")?),
                receipt: field("receipt").map(Cow::Borrowed),
            });
        }
        if let Some(base) = field("base") {
            let parts = json::array(base)?;
            let [table, row, value] = parts.as_slice() else {
                return Err(unreadable("a base is not [table, row, value]"));
            };
            let Value::Object(value) = json::value(value.get())? else {
                return Err(unreadable("a base is not an object"));
            };
            return Ok(Written::Base {
                identity: Cow::Owned(string(required("identity")?)?),
                table: Cow::Owned(string(table.get())?),
                row: Cow::Owned(string(row.get())?),
                value,
            });
        }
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
                .map(|ids| Written::Settled(Cow::Owned(ids)));
        }
        if let Some(bound) = field("bound") {
            return Ok(Written::Bound {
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
            return Ok(Written::Kept(Cow::Owned(Kept {
                file,
                runs: runs_decode(runs)?,
                left: field("left")
                    .map(runs_decode)
                    .transpose()?
                    .unwrap_or_default(),
            })));
        }
        Err(unreadable("a frame of a kind this version does not hold"))
    }
}

pub(crate) enum Keep {
    Row {
        table: String,
        id: String,
        value: Value,
    },
    File {
        id: String,
        content_type: Option<String>,
        source: Option<String>,
        created: i64,
        size: u64,
    },
}

impl Keep {
    /// An older file's index, read after a newer one's damage, can name another partition's item.
    fn decode(payload: &[u8], identity: &str, whole: bool) -> Result<Self, StorageError> {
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
                value: if whole {
                    match json::value(value.get())? {
                        object @ Value::Object(_) => object,
                        _ => return Err(unreadable("a kept row's value is not an object")),
                    }
                } else {
                    Value::Null
                },
            });
        }
        if let Some(id) = field("file") {
            let shape = || unreadable("a kept file's meta is not [type, source, created]");
            let parts = json::array(required("meta")?)?;
            let [content_type, source, created] = parts.as_slice() else {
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
                source: text(source)?,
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

fn call_head(id: &str, identity: &str, path: &str, out: &mut String) {
    out.push_str("{\"call\":");
    json::write_text(id, out);
    out.push_str(",\"identity\":");
    json::write_text(identity, out);
    out.push_str(",\"path\":");
    json::write_text(path, out);
    out.push_str(",\"args\":");
}

fn call_inserts(inserts: &[(String, String)], out: &mut String) {
    out.push_str(",\"inserts\":");
    pairs(inserts, out);
    out.push_str(",\"images\":");
}

fn base_payload(identity: &str, table: &str, row: &str, value: &Object, out: &mut String) {
    out.push_str("{\"base\":[");
    json::write_text(table, out);
    out.push(',');
    json::write_text(row, out);
    out.push(',');
    json::write_object(value, out);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

fn row_payload(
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

pub(crate) struct Filed<'a> {
    pub(crate) id: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) source: Option<&'a str>,
    pub(crate) created: i64,
    pub(crate) size: u64,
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
        optional(self.source, out);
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

struct Header {
    version: u8,
    epoch: u64,
    region: u64,
    sum: u32,
    /// docs/spec/storage/outbox.md, Left: whether the other file of calls is left.
    left: bool,
    id: [u8; 16],
    /// The copy read, which a mend writes again as it lay.
    bytes: [u8; SEALED_HEADER],
}

impl Header {
    /// Where the file's frames begin.
    const fn frames(&self) -> u64 {
        (COPY
            + if seals(self.version) {
                SEALED_HEADER
            } else {
                HEADER
            }) as u64
    }

    /// A header of this format, both copies, its tag under a nonce drawn for it.
    fn new(
        cipher: &Cipher,
        id: [u8; 16],
        epoch: u64,
        (region, sum): (u64, u32),
        left: bool,
    ) -> Self {
        let mut bytes = [0u8; SEALED_HEADER];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8] = VERSION;
        bytes[9] = u8::from(left);
        bytes[12..20].copy_from_slice(&epoch.to_be_bytes());
        bytes[20..28].copy_from_slice(&region.to_be_bytes());
        bytes[28..32].copy_from_slice(&sum.to_be_bytes());
        let own = checksum(&bytes[..32]);
        bytes[32..HEADER].copy_from_slice(&own.to_be_bytes());
        bytes[HEADER..HEADER + 16].copy_from_slice(&id);
        let nonce = cipher.nonce();
        bytes[HEADER + 16..HEADER + 16 + NONCE].copy_from_slice(&nonce);
        let tag = cipher.seal(&Self::data(&id, &bytes), &nonce, &mut []);
        bytes[HEADER + 16 + NONCE..].copy_from_slice(&tag);
        Self {
            version: VERSION,
            epoch,
            region,
            sum,
            left,
            id,
            bytes,
        }
    }

    fn data(id: &[u8; 16], bytes: &[u8]) -> Data {
        Data::new(Kind::Outbox, id, &[&[0], &bytes[8..HEADER]])
    }

    const fn size(&self) -> usize {
        if seals(self.version) {
            SEALED_HEADER
        } else {
            HEADER
        }
    }

    fn write(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        file.write(0, &self.bytes)?;
        file.write(COPY as u64, &self.bytes)
    }

    /// docs/spec/storage/outbox.md, Current and Left: a copy whose read fails holds nothing, and a
    /// file neither of whose copies holds, one for a read that failed, is unread.
    fn read(file: &dyn lsm::File, cipher: &Cipher) -> Result<Headed, StorageError> {
        let mut unread = false;
        for at in [0, COPY as u64] {
            let mut head = [0; SEALED_HEADER];
            match file.read(at, &mut head) {
                Ok(read) => {
                    if let Some(header) = Self::decode(&head[..read], cipher)? {
                        return Ok(Headed::Holds(header));
                    }
                }
                Err(_) => unread = true,
            }
        }
        Ok(if unread {
            Headed::Unread
        } else {
            Headed::Absent
        })
    }

    /// docs/spec/storage/outbox.md, Current
    fn mend(&self, file: &dyn lsm::File) {
        let bytes = &self.bytes[..self.size()];
        for at in [0, COPY as u64] {
            let mut head = [0; SEALED_HEADER];
            let head = &mut head[..bytes.len()];
            let whole = file.read(at, head).is_ok_and(|read| read == bytes.len());
            if !whole || head != bytes {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a header copy not mended is read past: the other copy holds the \
                        header"
                )]
                file.write(at, bytes).ok();
            }
        }
    }

    /// The header `bytes` begin with: `None` for a copy that holds none (empty, torn, never
    /// written, or sealed under another key: docs/spec/storage/outbox.md, Key), and a refusal for
    /// one of a version this build does not read.
    fn decode(bytes: &[u8], cipher: &Cipher) -> Result<Option<Self>, StorageError> {
        let Some(head) = bytes.get(..HEADER) else {
            return Ok(None);
        };
        let word =
            |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let long = |at: usize| (u64::from(word(at)) << 32) | u64::from(word(at + 4));
        if &head[..8] != MAGIC || checksum(&head[..32]) != word(32) {
            return Ok(None);
        }
        let version = head[8];
        if !(version == VERSION || version == SEALED || SUMMED.contains(&version))
            || head[9] > u8::from(seals(version))
            || head[10..12] != [0, 0]
        {
            return Err(unreadable(&format!(
                "version {version} is not one this build reads"
            )));
        }
        let mut copy = [0u8; SEALED_HEADER];
        let mut id = [0u8; 16];
        if seals(version) {
            let Some(sealed) = bytes.get(..SEALED_HEADER) else {
                return Ok(None);
            };
            copy.copy_from_slice(sealed);
            id.copy_from_slice(&sealed[HEADER..HEADER + 16]);
            let mut nonce = [0u8; NONCE];
            nonce.copy_from_slice(&sealed[HEADER + 16..HEADER + 16 + NONCE]);
            if !cipher.open(
                &Self::data(&id, sealed),
                &nonce,
                &mut [],
                &sealed[HEADER + 16 + NONCE..],
            ) {
                return Ok(None);
            }
        } else {
            copy[..HEADER].copy_from_slice(head);
        }
        Ok(Some(Self {
            version,
            epoch: long(12),
            region: long(20),
            sum: word(28),
            left: head[9] == 1,
            id,
            bytes: copy,
        }))
    }
}

/// What a file of calls' two header copies hold.
enum Headed {
    Holds(Header),
    Absent,
    Unread,
}

#[cfg(feature = "bench")]
impl Headed {
    fn header(self) -> Option<Header> {
        match self {
            Self::Holds(header) => Some(header),
            Self::Absent | Self::Unread => None,
        }
    }
}

/// A file read forward a window at a time, no further than `limit`, each frame checked, and
/// opened in place when sealed.
struct Reader {
    file: Arc<dyn lsm::File>,
    form: Form,
    buffer: Vec<u8>,
    from: u64,
    start: usize,
    limit: u64,
    /// Where the frames opened in the buffer end: a seek before it reads the file again, since
    /// the buffer holds what they opened to.
    opened: u64,
    /// docs/spec/storage/outbox.md, Current: at an open, a read that fails ends the frames as one
    /// that does not hold, and is recorded in `unread`. Once a window's read failed, each read
    /// takes only what the next frame needs, so the frames end at the one the failure lies in.
    scanning: bool,
    narrow: bool,
    unread: bool,
    /// docs/spec/storage/outbox.md, Version: the region's checksum, over each frame as it lies
    /// that ends by `summing`.
    sum: Option<lsm::Running>,
    summing: u64,
}

impl Reader {
    fn new(file: Arc<dyn lsm::File>, form: Form, at: u64, limit: u64) -> Self {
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

    /// The next frame, once its checksum or tag holds; `None` at the first that does not.
    fn frame(&mut self) -> Result<Option<Laid<'_>>, StorageError> {
        let Some(length) = self.head()? else {
            return Ok(None);
        };
        let (head, tail) = (self.form.head(), self.form.tail());
        let total = head + length + tail;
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
        let holds = match &self.form {
            Form::Summed => {
                let sum = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
                checksum(&frame[head..]) == sum
            }
            Form::Sealed(sealing) => {
                let (top, rest) = frame.split_at_mut(head);
                let (payload, tag) = rest.split_at_mut(length);
                let mut nonce = [0; NONCE];
                nonce.copy_from_slice(&top[4..]);
                sealing.cipher.open(&sealing.data(at), &nonce, payload, tag)
            }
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
        let Some(length) = self.head()? else {
            return Ok(false);
        };
        let at = self.at() + (self.form.head() + length + self.form.tail()) as u64;
        if at > self.limit {
            return Ok(false);
        }
        self.seek(at, self.limit);
        Ok(true)
    }

    fn head(&mut self) -> Result<Option<usize>, StorageError> {
        if !self.fill(self.form.head())? {
            return Ok(None);
        }
        let head = &self.buffer[self.start..self.start + 4];
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        Ok((length > 0).then_some(length))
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

    /// Takes `bytes` into the buffer, each part sealed by `stream` in place there once copied,
    /// then fed to `sum` as written.
    fn seal(
        &mut self,
        bytes: &[u8],
        stream: &mut lsm::Stream,
        cipher: &Cipher,
        sum: &mut Option<lsm::Running>,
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

/// Frames written forward from `at` a piece at a time, each sealed as it is copied into the piece
/// (docs/spec/storage/outbox.md, Append).
struct Writer<'f> {
    pieces: Pieces<'f>,
    text: String,
    sealing: Sealing,
    /// docs/spec/storage/outbox.md, Version: the region's checksum, over its frames as written.
    sum: Option<lsm::Running>,
}

impl<'f> Writer<'f> {
    fn new(file: &'f dyn lsm::File, at: u64, sealing: Sealing) -> Self {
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

    /// Lays `frame` as a frame of its one record.
    fn written(&mut self, frame: &Written<'_>) -> Result<Spot, StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        let [args, images] = frame.payload(&mut text);
        let size = text.len() + args.1.len() + images.1.len();
        let length = u32::try_from(size).map_err(|_| oversized())?;
        let mut head = [frame.kind(), 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let laid = self.laid(text.as_bytes(), &[(0, &head), args, images]);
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

    /// Lays a frame of one record of `kind`, its body `body`.
    fn record(&mut self, kind: u8, body: &[u8]) -> Result<Spot, StorageError> {
        let length = u32::try_from(body.len()).map_err(|_| oversized())?;
        let mut head = [kind, 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let (at, length) = self.laid(&[], &[(0, &head), (0, body)])?;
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

    /// Lays one frame, its payload `text` with each splice's text at its place: answers where it
    /// lies and its length.
    fn laid(
        &mut self,
        text: &[u8],
        splices: &[(usize, &[u8])],
    ) -> Result<(u64, u64), StorageError> {
        let long: usize = splices.iter().map(|(_, text)| text.len()).sum();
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
        pieces.push(&head).map_err(io)?;
        let mut stream = cipher.stream(&sealing.data(at), &nonce);
        if let Some(sum) = sum.as_mut() {
            sum.feed(&head);
        }
        let mut from = 0;
        for &(place, spliced) in splices {
            for part in [&text[from..place], spliced] {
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

    /// Lays one frame of `length` bytes read from `source` at `at` a piece at a time, sealed as
    /// carried into kept `file`, where no reader opens it, so it reads as damage of that length at
    /// its place (docs/spec/storage/outbox.md, Damaged). A read that fails answers `Ok(Err)`.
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

    /// Writes the next frame at `at`, dropping what is staged past it: a copy that failed leaves
    /// no dead bytes for the next to pass (docs/spec/storage/outbox.md, Shelved).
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

/// The kept items of one partition, read from its runs a window at a time.
pub(crate) struct Items {
    reader: Reader,
    runs: Vec<(u64, u64)>,
    identity: String,
    whole: bool,
    run: usize,
    from: u64,
    end: u64,
    rest: u64,
    open: bool,
    damaged: Vec<(u64, u64)>,
}

impl Items {
    fn new(file: Arc<dyn lsm::File>, form: Form, runs: Vec<(u64, u64)>, identity: &str) -> Self {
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
    pub(crate) fn next(&mut self) -> Result<Option<Keep>, StorageError> {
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
                Keep::Row { .. } => 0,
            };
            self.open = true;
            return Ok(Some(keep));
        }
    }

    pub(crate) fn chunk(&mut self) -> Result<Option<&[u8]>, StorageError> {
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

    /// Ends the item last read, past the chunks not read yet: where it lies and its length.
    pub(crate) fn done(&mut self) -> Result<(u64, u64), StorageError> {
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
                let around = (self.reader.form.head() + self.reader.form.tail()) as u64;
                self.rest = self.rest.saturating_sub(self.reader.at() - at - around);
            }
            self.open = false;
            self.end = self.reader.at();
        }
        Ok((self.from, self.end - self.from))
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub(crate) fn abandon(&mut self) -> Result<(), StorageError> {
        let extent = self.done()?;
        self.damaged.push(extent);
        Ok(())
    }

    pub(crate) const fn damaged(&self) -> usize {
        self.damaged.len()
    }
}

/// Where a live call's frame lies in the current file, and the base each of its images of a
/// written row stands on, in order.
struct Call {
    id: String,
    identity: String,
    spot: Spot,
    bases: Vec<usize>,
}

/// Where a base record lies in the current file, how many live calls stand on it (one no live
/// call stands on is dead), and its row.
struct Base {
    spot: Spot,
    uses: usize,
    row: Row,
}

/// Each live call and base of the current file: docs/spec/storage/outbox.md, Index.
#[derive(Default)]
struct Rows {
    calls: Vec<Option<Call>>,
    at: FxHashMap<String, usize>,
    bases: Vec<Base>,
    newest: FxHashMap<Row, usize>,
    /// docs/spec/storage/outbox.md, Framed: each live call's framed record, where it lies.
    framed: FxHashMap<String, (Framing, Spot)>,
}

/// docs/spec/storage/outbox.md, Batch: a batch of the store the file names last, where it lies.
#[derive(Clone, Copy)]
struct Batch {
    sequence: u64,
    spot: Spot,
}

/// What the current file of calls holds, by the frames read or written into it.
#[derive(Default)]
struct Index {
    rows: Option<Rows>,
    bound: FxHashMap<String, String>,
    /// The partitions renames were bound in since the region was written, each with the device ids
    /// it renamed.
    renamed: FxHashMap<String, Vec<String>>,
    rewrites: u64,
    kept: Kept,
    listed: u64,
    /// Bytes of the live calls' records, the bases they stand on, a kept index naming any run and
    /// the batches no fold has made durable, and of everything else past the header; without
    /// `rows`, a settled call's are its share of `live` (docs/spec/storage/outbox.md, Compact).
    live: u64,
    dead: u64,
    calls: u64,
    /// docs/spec/storage/outbox.md, Compact
    waits: u64,
    /// docs/spec/storage/outbox.md, Batch: the store the file names last, the first of its
    /// batches a replay still reads, and its batches from there on, in order.
    store: Option<[u8; 16]>,
    floor: Option<([u8; 16], u64)>,
    batches: std::collections::VecDeque<Batch>,
}

impl Index {
    fn scanning() -> Self {
        Self {
            rows: Some(Rows::default()),
            ..Self::default()
        }
    }

    /// Takes each record of `frame` into the index, `each` seeing each first; the bytes of the
    /// frame no record weighs are dead.
    fn frame(
        &mut self,
        frame: &Laid<'_>,
        each: &mut dyn FnMut(&Record<'_>),
    ) -> Result<(), StorageError> {
        let records = records(frame.payload())?;
        let whole = records.len() == 1;
        let mut weights = 0;
        for (record, from, size) in records {
            each(&record);
            let weight = if whole {
                frame.length()
            } else {
                (RECORD + size) as u64
            };
            weights += weight;
            let spot = Spot {
                at: frame.at,
                length: frame.length(),
                from,
                size,
                weight,
            };
            self.record(record, spot)?;
        }
        self.dead += frame.length().saturating_sub(weights);
        Ok(())
    }

    fn record(&mut self, record: Record<'_>, spot: Spot) -> Result<(), StorageError> {
        match record {
            Record::Written(written) => self.take(written, spot),
            Record::Framed(id, framing) => {
                self.take_framed(&id, framing, spot);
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
        }
    }

    /// Takes a record lying at `spot` into the index.
    fn take(&mut self, frame: Written<'_>, spot: Spot) -> Result<(), StorageError> {
        match frame {
            Written::Call {
                id,
                identity,
                images,
                ..
            } => {
                let rows = rows(&images)?;
                self.take_call(
                    &id,
                    &identity,
                    &mut rows
                        .iter()
                        .map(|(table, row, based)| (table.as_str(), row.as_str(), *based)),
                    spot,
                )
            }
            Written::Base {
                identity,
                table,
                row,
                ..
            } => {
                self.take_base(
                    (identity.into_owned(), table.into_owned(), row.into_owned()),
                    spot,
                );
                Ok(())
            }
            Written::Settled(ids) => {
                self.take_settled(&ids, spot.weight);
                Ok(())
            }
            Written::Bound { identity, pairs } => {
                self.take_bound(&identity, &pairs, spot.weight);
                Ok(())
            }
            Written::Kept(kept) => {
                self.take_kept(kept.into_owned(), spot.weight);
                Ok(())
            }
        }
    }

    /// Takes a record an append wrote at `spot` into the index.
    fn taken(&mut self, taken: Taken<'_>, spot: Spot) -> Result<(), StorageError> {
        match taken {
            Taken::Call { id, identity } => {
                self.take_call(id, identity, &mut std::iter::empty(), spot)
            }
            Taken::Settled(ids) => {
                self.take_settled(ids, spot.weight);
                Ok(())
            }
            Taken::Bound(identity, pairs) => {
                self.take_bound(identity, pairs, spot.weight);
                Ok(())
            }
            Taken::Framed(id, framing) => {
                self.take_framed(id, framing.clone(), spot);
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
        }
    }

    /// Takes call `id` of `identity`'s partition into the index, standing on the newest base of
    /// each row `rows` names it wrote as what it changed against that base, by table and id.
    fn take_call(
        &mut self,
        id: &str,
        identity: &str,
        rows: &mut dyn Iterator<Item = (&str, &str, bool)>,
        spot: Spot,
    ) -> Result<(), StorageError> {
        let Some(held) = &mut self.rows else {
            self.live += spot.weight;
            self.calls += 1;
            return Ok(());
        };
        // A call appended again stands where it first stood; its later record is dead.
        if held.at.contains_key(id) {
            self.dead += spot.weight;
            return Ok(());
        }
        let mut bases = Vec::new();
        for (table, row, based) in rows {
            if !based {
                continue;
            }
            let base = *held
                .newest
                .get(&(identity.to_owned(), table.to_owned(), row.to_owned()))
                .ok_or_else(|| unreadable("an image stands on no base"))?;
            let stood = &mut held.bases[base];
            stood.uses += 1;
            if stood.uses == 1 {
                self.dead -= stood.spot.weight;
                self.live += stood.spot.weight;
            }
            bases.push(base);
        }
        self.live += spot.weight;
        self.calls += 1;
        held.at.insert(id.to_owned(), held.calls.len());
        held.calls.push(Some(Call {
            id: id.to_owned(),
            identity: identity.to_owned(),
            spot,
            bases,
        }));
        Ok(())
    }

    fn take_base(&mut self, row: Row, spot: Spot) {
        let Some(held) = &mut self.rows else {
            self.live += spot.weight;
            return;
        };
        self.dead += spot.weight;
        held.newest.insert(row.clone(), held.bases.len());
        held.bases.push(Base { spot, uses: 0, row });
    }

    fn take_settled(&mut self, ids: &[String], weight: u64) {
        self.dead += weight;
        let Some(held) = &mut self.rows else {
            let settled = (ids.len() as u64).min(self.calls);
            if settled > 0 {
                let share = if settled == self.calls {
                    self.live
                } else {
                    self.live / self.calls * settled
                };
                self.live -= share;
                self.dead += share;
                self.calls -= settled;
            }
            return;
        };
        for id in ids {
            if let Some((_, spot)) = held.framed.remove(id) {
                self.live -= spot.weight;
                self.dead += spot.weight;
            }
            let Some(call) = held
                .at
                .remove(id)
                .and_then(|index| held.calls[index].take())
            else {
                continue;
            };
            self.calls -= 1;
            self.live -= call.spot.weight;
            self.dead += call.spot.weight;
            for base in call.bases {
                let stood = &mut held.bases[base];
                stood.uses -= 1;
                if stood.uses == 0 {
                    self.live -= stood.spot.weight;
                    self.dead += stood.spot.weight;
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
        self.bound.extend(pairs.iter().cloned());
    }

    /// docs/spec/storage/outbox.md, Shelved
    fn take_kept(&mut self, kept: Kept, weight: u64) {
        if self.kept.any() {
            self.live -= self.listed;
            self.dead += self.listed;
        }
        if kept.any() {
            self.live += weight;
        } else {
            self.dead += weight;
        }
        self.rewrites = self.rewriting(&kept);
        self.kept = kept;
        self.listed = weight;
    }

    /// docs/spec/storage/outbox.md, Framed: live while its call is.
    fn take_framed(&mut self, id: &str, framing: Framing, spot: Spot) {
        let Some(held) = &mut self.rows else {
            self.live += spot.weight;
            return;
        };
        if !held.at.contains_key(id) {
            self.dead += spot.weight;
            return;
        }
        if let Some((_, before)) = held.framed.insert(id.to_owned(), (framing, spot)) {
            self.live -= before.weight;
            self.dead += before.weight;
        }
        self.live += spot.weight;
    }

    /// docs/spec/storage/outbox.md, Batch: the batches before a record naming another store are
    /// dead, and so is the record itself, which a compaction lays again before the batches.
    fn take_store(&mut self, store: [u8; 16], weight: u64) {
        self.dead += weight;
        if self.store == Some(store) {
            return;
        }
        for batch in self.batches.drain(..) {
            self.live -= batch.spot.weight;
            self.dead += batch.spot.weight;
        }
        self.store = Some(store);
    }

    fn take_batch(&mut self, sequence: u64, spot: Spot) {
        let below = self
            .floor
            .is_some_and(|(of, floor)| Some(of) == self.store && sequence < floor);
        if self.store.is_none() || below {
            self.dead += spot.weight;
            return;
        }
        self.live += spot.weight;
        self.batches.push_back(Batch { sequence, spot });
    }

    /// docs/spec/storage/outbox.md, Recycled: store `store`'s batches below `floor` are dead.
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
            self.live -= batch.spot.weight;
            self.dead += batch.spot.weight;
        }
    }

    fn rewriting(&self, kept: &Kept) -> u64 {
        kept.runs
            .iter()
            .chain(&kept.left)
            .filter(|run| self.renamed.contains_key(&run.identity))
            .map(|run| run.length)
            .sum()
    }

    /// docs/spec/storage/outbox.md, Compact
    fn due(&self, end: u64) -> bool {
        end >= self.waits && self.dead >= (self.live + self.rewrites).max(RESERVE as u64)
    }
}

struct Scanned {
    index: Index,
    end: u64,
    last: Option<u64>,
    /// docs/spec/storage/outbox.md, Left: whether the frames end at a read that failed.
    unread: bool,
    /// The calls a frame names, called or settled, when the scan was asked for them.
    known: FxHashSet<String>,
}

/// What a scan of a file of calls found.
enum Scan {
    Holds(Box<Scanned>),
    /// Its region does not hold.
    Damaged,
    /// A read of its region failed.
    Unread,
}

/// Reads every frame of `file` past its header, a window at a time, once its region holds. A frame
/// of the region whose kind this version does not hold refuses the open only once the region is
/// found to hold. A region holds once each of its frames does and its checksum, over its frames as
/// they lie, does too. With `knowing`, each call a frame names is gathered.
fn scan(
    file: &Arc<dyn lsm::File>,
    form: Form,
    header: &Header,
    size: u64,
    knowing: bool,
) -> Result<Scan, StorageError> {
    let start = header.frames();
    let region = start.saturating_add(header.region);
    let mut reader = Reader::new(Arc::clone(file), form, start, size);
    reader.scanning = true;
    reader.sum = Some(lsm::Running::new());
    reader.summing = region;
    let held = |reader: &Reader| {
        reader
            .sum
            .as_ref()
            .is_some_and(|sum| sum.finish() == header.sum)
    };
    let mut index = Index::scanning();
    let mut known = FxHashSet::default();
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
            break;
        };
        let (at, length) = (frame.at, frame.length());
        if !checked {
            if at >= region {
                if at != region || !summed {
                    return Ok(Scan::Damaged);
                }
                if let Some(error) = refused {
                    return Err(error);
                }
                checked = true;
            } else if at + length > region {
                return Ok(Scan::Damaged);
            }
        }
        if refused.is_none() {
            let taken = index.frame(&frame, &mut |record| {
                if knowing {
                    match record {
                        Record::Written(Written::Call { id, .. }) => {
                            known.insert(id.clone().into_owned());
                        }
                        Record::Written(Written::Settled(ids)) => {
                            known.extend(ids.iter().cloned());
                        }
                        _ => {}
                    }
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

pub(crate) type Restoring<'a> =
    &'a mut dyn FnMut(&mut Items, &Latest, &mut Vec<(u64, u64)>) -> Result<usize, StorageError>;

/// docs/spec/storage/outbox.md, Renames
struct Laying {
    rows: FxHashMap<Row, usize>,
    of: Vec<Option<usize>>,
    newest: Vec<Option<usize>>,
}

impl Laying {
    fn new(bases: usize) -> Self {
        Self {
            rows: FxHashMap::default(),
            of: vec![None; bases],
            newest: Vec::new(),
        }
    }

    fn row(&mut self, base: usize, rows: &Rows, bound: &FxHashMap<String, String>) -> usize {
        if let Some(row) = self.of[base] {
            return row;
        }
        let (identity, table, row) = &rows.bases[base].row;
        let resolved = (
            identity.clone(),
            table.clone(),
            resolve(bound, row).to_owned(),
        );
        let next = self.rows.len();
        let row = *self.rows.entry(resolved).or_insert(next);
        if row == next {
            self.newest.push(None);
        }
        self.of[base] = Some(row);
        row
    }
}

/// The two files of calls, the two kept files, and what the current ones hold.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the open: written, durable, holding and left"
)]
pub(crate) struct Outbox {
    files: [Arc<dyn lsm::File>; 2],
    shelves: [Arc<dyn lsm::File>; 2],
    cipher: Arc<Cipher>,
    /// docs/spec/storage/outbox.md, Version: the outbox's id, and the formats the current file and
    /// the runs its kept index names are in.
    id: [u8; 16],
    version: u8,
    shelved: u8,
    current: usize,
    epoch: u64,
    /// Where the next frame goes in the current file.
    end: u64,
    /// The bytes the current file holds: its frames, then zeros.
    held: u64,
    index: Index,
    filled: [u64; 2],
    /// The runs a keep under way wrote, and once it appended its index, the
    /// index before it, which a keep that fails writes again.
    keeping: Vec<Run>,
    unkept: Option<Kept>,
    naming: Option<Kept>,
    named: usize,
    /// Kept files to empty once an index naming none of their bytes is written, and once it is
    /// synced.
    retiring: [bool; 2],
    retired: [bool; 2],
    /// docs/spec/storage/outbox.md, Key: the file of calls beside the current one an open found of
    /// an earlier format, or holding bytes but no header, emptied by the first fence or sync after
    /// the current file is ordered, or by the compaction that lays into it.
    earlier: Option<usize>,
    /// Whether frames were written since the last sync, and whether the current file has been
    /// synced since it became current: until then the other file is what a power cut falls back
    /// to, so no compaction may overwrite it.
    written: bool,
    durable: bool,
    /// docs/spec/storage/outbox.md, Compact
    pinned: [bool; 2],
    /// docs/spec/storage/outbox.md, Index
    holding: bool,
    /// docs/spec/storage/outbox.md, Batch: the frames the open transaction's commit carries,
    /// and what failed the last batch.
    carried: Vec<Frame>,
    failure: Option<StorageError>,
    /// docs/spec/storage/outbox.md, Left: whether the other file of calls is left, which nothing
    /// writes, no compaction lays into and no move of a kept file overwrites; what the store's
    /// open must write once the store opened; whether this open left it; and what it holds once
    /// a reopen read it whole.
    left: bool,
    renew: Renew,
    /// docs/spec/storage/outbox.md, Batch: whether a file this open found left may hold batches
    /// past the current file's.
    ahead: bool,
    rejoining: Option<Rejoin>,
    /// The highest epoch a header read names, below every epoch laid after it.
    floor: u64,
    /// The current file's region and its checksum, which its header names.
    region: (u64, u32),
}

/// docs/spec/storage/outbox.md, Left: what the open leaves for the store's to write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Renew {
    Nothing,
    /// The current file's header names the other file left.
    Mark,
    /// The current file's frames end at a read that failed: what it read is laid as the other
    /// file under the next epoch, which then names it left.
    Relay,
    /// The other file is left and the current one holds nothing: the header it is laid with
    /// names it so.
    Record,
}

/// A left file of calls a reopen read whole: its epoch and form, where its frames end, what it
/// holds, and the calls the current file names.
struct Rejoin {
    file: usize,
    epoch: u64,
    form: Form,
    end: u64,
    index: Index,
    known: FxHashSet<String>,
}

impl Outbox {
    /// Reads the outbox `files` hold under `cipher`: the current file's live calls, bindings and
    /// kept index. A current file of an earlier format is read as it lies until
    /// [`Self::upgrade`] writes it again in this one (docs/spec/storage/outbox.md, Key).
    pub(crate) fn open(
        files: [Arc<dyn lsm::File>; 4],
        cipher: Arc<Cipher>,
    ) -> Result<Self, StorageError> {
        let [first, second, kept, other] = files;
        let files = [first, second];
        let shelves = [kept, other];
        let mut headers = Vec::with_capacity(2);
        let mut unread = [false; 2];
        for (index, file) in files.iter().enumerate() {
            match Header::read(file.as_ref(), &cipher)? {
                Headed::Holds(header) => headers.push((index, header)),
                Headed::Unread => unread[index] = true,
                Headed::Absent => {}
            }
        }
        headers.sort_unstable_by_key(|(_, header)| std::cmp::Reverse((header.left, header.epoch)));
        let mut versions = [None; 2];
        let mut epochs = [0; 2];
        for (index, header) in &headers {
            versions[*index] = Some(header.version);
            epochs[*index] = header.epoch;
        }
        let filled = [
            shelves[0].size().map_err(io)?,
            shelves[1].size().map_err(io)?,
        ];
        let mut outbox = Self::new(files, shelves, cipher, filled, epochs[0].max(epochs[1]));
        let mut headers: Vec<Option<(usize, Header)>> = headers.into_iter().map(Some).collect();
        for slot in 0..headers.len() {
            let Some((index, header)) = headers[slot].take() else {
                continue;
            };
            let size = outbox.files[index].size().map_err(io)?;
            outbox.id = header.id;
            outbox.version = header.version;
            let form = outbox.form(Place::Calls(header.epoch));
            let scanned = match scan(&outbox.files[index], form, &header, size, header.left)? {
                Scan::Holds(scanned) => *scanned,
                Scan::Unread => {
                    unread[index] = true;
                    continue;
                }
                Scan::Damaged => continue,
            };
            let other = 1 - index;
            outbox.current = index;
            outbox.shelved = header.version;
            outbox.epoch = header.epoch;
            outbox.region = (header.region, header.sum);
            outbox.end = scanned.end;
            outbox.held = size;
            outbox.index = scanned.index;
            outbox.holding = true;
            outbox.left = header.left || unread[other];
            outbox.ahead = unread[other]
                && !header.left
                && (versions[other].is_none() || epochs[other] > header.epoch);
            if outbox.left && header.version != VERSION {
                return Err(unrenewed());
            }
            if scanned.unread {
                if outbox.left {
                    return Err(unrenewed());
                }
                outbox.renew = Renew::Relay;
            } else {
                header.mend(outbox.files[index].as_ref());
                outbox.cut(scanned.last)?;
                if !header.left && outbox.left {
                    outbox.renew = Renew::Mark;
                }
            }
            // docs/spec/storage/outbox.md, Order
            outbox.written = true;
            for (file, retired) in outbox.retired.iter_mut().enumerate() {
                *retired = !outbox.index.kept.names(file);
            }
            if !outbox.left {
                let earlier = match versions[other] {
                    Some(version) => version != VERSION || epochs[other] > header.epoch,
                    None => outbox.files[other].size().map_err(io)? > 0,
                };
                outbox.earlier = earlier.then_some(other);
            }
            if header.left && !unread[other] {
                let read = headers
                    .iter_mut()
                    .find_map(|slot| slot.take_if(|(index, _)| *index == other));
                outbox.rejoining =
                    outbox.reread(other, read.map(|(_, header)| header), scanned.known)?;
            }
            return Ok(outbox);
        }
        if unread[0] && unread[1] {
            return Err(unrenewed());
        }
        outbox.id = outbox.cipher.id();
        outbox.version = VERSION;
        outbox.left = unread.contains(&true);
        if outbox.left {
            outbox.renew = Renew::Record;
        }
        outbox.current = usize::from(unread[0]);
        Ok(outbox)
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
            version: VERSION,
            shelved: VERSION,
            current: 0,
            epoch: 0,
            end: 0,
            held: 0,
            index: Index::default(),
            filled,
            keeping: Vec::new(),
            unkept: None,
            naming: None,
            named: 0,
            retiring: [false; 2],
            retired: [false; 2],
            earlier: None,
            written: false,
            durable: false,
            pinned: [true; 2],
            holding: false,
            carried: Vec::new(),
            failure: None,
            left: false,
            renew: Renew::Nothing,
            ahead: false,
            rejoining: None,
            floor,
            region: (0, lsm::Running::new().finish()),
        }
    }

    /// docs/spec/storage/outbox.md, Left: reads the left file of calls `file` again, under its
    /// header `header` when one holds, for what a rejoin takes: `None` while a read of it fails.
    fn reread(
        &self,
        file: usize,
        header: Option<Header>,
        known: FxHashSet<String>,
    ) -> Result<Option<Rejoin>, StorageError> {
        let mut rejoin = Rejoin {
            file,
            epoch: 0,
            form: Form::Summed,
            end: 0,
            index: Index::scanning(),
            known,
        };
        let Some(header) = header else {
            return Ok(Some(rejoin));
        };
        let size = self.files[file].size().map_err(io)?;
        rejoin.epoch = header.epoch;
        rejoin.form = Self::formed(
            header.version,
            Sealing {
                cipher: Arc::clone(&self.cipher),
                id: header.id,
                place: Place::Calls(header.epoch),
            },
        );
        match scan(&self.files[file], rejoin.form.clone(), &header, size, false)? {
            Scan::Holds(scanned) if !scanned.unread => {
                rejoin.index = scanned.index;
                rejoin.end = scanned.end;
            }
            Scan::Holds(_) | Scan::Unread => return Ok(None),
            Scan::Damaged => {}
        }
        Ok(Some(rejoin))
    }

    /// docs/spec/storage/outbox.md, Key and Left: once the store opened, writes a current file of
    /// an earlier format again in this one, or lays one
    /// whose frames end at a read that failed as the other file, leaving out the calls `settled`
    /// names, or names the other file left in the current one's header; answers whether it laid a
    /// file. One that fails refuses the open, every file of calls and the kept file its index
    /// names left for the next open to write again.
    pub(crate) fn upgrade(&mut self, settled: &[String]) -> Result<bool, StorageError> {
        if self.renew == Renew::Mark {
            self.mark(true).map_err(aborted)?;
        }
        if self.renew != Renew::Relay {
            self.renew = Renew::Nothing;
        }
        if self.renew == Renew::Nothing && self.version == VERSION {
            return Ok(false);
        }
        self.rewrite(settled).map_err(aborted)?;
        Ok(true)
    }

    /// Syncs the current file, and when it is of an earlier format moves the runs its kept index
    /// names, sealed, to the other kept file under a fresh id, then compacts: the sync that makes
    /// it durable empties the earlier files. One whose frames end at a read that failed is left
    /// whole instead, named by the file laid (docs/spec/storage/outbox.md, Left).
    fn rewrite(&mut self, settled: &[String]) -> Result<(), StorageError> {
        let relaying = self.renew == Renew::Relay;
        // docs/spec/storage/outbox.md, Version: the sealed format before this one keeps its id and
        // its kept runs, which this one reads as they lie.
        let upgrading = !seals(self.version);
        if upgrading {
            self.id = self.cipher.id();
        }
        self.left = relaying;
        self.sync()?;
        self.index.take_settled(settled, 0);
        let from = self.current;
        let kept = self.index.kept.clone();
        if upgrading && !kept.runs.is_empty() {
            let moved = self.move_runs(&kept, true)?;
            self.retiring[kept.file] = moved.left.is_empty();
            self.naming = Some(moved);
        }
        self.shelved = VERSION;
        self.compact(false)?;
        self.renew = Renew::Nothing;
        if !relaying {
            self.earlier = Some(from);
        }
        self.sync()
    }

    /// Writes the current file's header again, both copies, naming the other file of calls left
    /// or not, and syncs it (docs/spec/storage/outbox.md, Left).
    fn mark(&mut self, left: bool) -> Result<(), StorageError> {
        let header = Header::new(&self.cipher, self.id, self.epoch, self.region, left);
        let file = self.files[self.current].as_ref();
        header.write(file).and_then(|()| file.sync()).map_err(io)?;
        self.left = left;
        Ok(())
    }

    pub(crate) const fn rejoining(&self) -> bool {
        self.rejoining.is_some()
    }

    /// docs/spec/storage/outbox.md, Left and Stale: once the left file read whole ends behind
    /// `recorded`, the position the store recorded for it, the live calls it holds that the
    /// current file names none of, in written order, for the store to settle those it lacks;
    /// none otherwise.
    #[cfg(feature = "bench")]
    pub(crate) fn behind(&self, recorded: Option<(u64, u64)>) -> Vec<(String, String)> {
        let Some(rejoin) = &self.rejoining else {
            return Vec::new();
        };
        if !recorded.is_some_and(|(epoch, end)| epoch == rejoin.epoch && rejoin.end < end) {
            return Vec::new();
        }
        rejoin
            .index
            .rows
            .iter()
            .flat_map(|rows| rows.calls.iter().flatten())
            .filter(|call| !rejoin.known.contains(&call.id))
            .map(|call| (call.id.clone(), call.identity.clone()))
            .collect()
    }

    /// docs/spec/storage/outbox.md, Left: appends each live call of the left file the current one
    /// names none of, but those `settled` names, after its bases, and the renames it bound that the
    /// current file lacks; then syncs it, empties the left file and writes the current one's
    /// header again naming none. One that fails refuses the open, the left file left whole.
    pub(crate) fn rejoin(&mut self, settled: &[String]) -> Result<(), StorageError> {
        let Some(rejoin) = self.rejoining.take() else {
            return Ok(());
        };
        self.rejoined(&rejoin, settled).map_err(aborted)
    }

    fn rejoined(&mut self, rejoin: &Rejoin, settled: &[String]) -> Result<(), StorageError> {
        let source = (Arc::clone(&self.files[rejoin.file]), rejoin.form.clone());
        let file = Arc::clone(&self.files[self.current]);
        let mut writer = Writer::new(
            file.as_ref(),
            self.end,
            self.sealing(Place::Calls(self.epoch)),
        );
        let mut index = std::mem::take(&mut self.index);
        let laid = Self::rejoining_lay(&mut index, rejoin, settled, &source, &mut writer)
            .and_then(|()| writer.flush());
        self.index = index;
        if let Err(error) = laid {
            return Err(self.withdraw(writer.end(), error));
        }
        self.end = writer.end();
        self.held = self.held.max(self.end);
        self.written = true;
        self.sync()?;
        let left = self.files[rejoin.file].as_ref();
        left.truncate(0).and_then(|()| left.sync()).map_err(io)?;
        self.mark(false)
    }

    fn rejoining_lay(
        index: &mut Index,
        rejoin: &Rejoin,
        settled: &[String],
        source: &(Arc<dyn lsm::File>, Form),
        writer: &mut Writer<'_>,
    ) -> Result<(), StorageError> {
        for (identity, renamed) in &rejoin.index.renamed {
            let pairs: Vec<(String, String)> = renamed
                .iter()
                .filter(|from| !index.bound.contains_key(*from))
                .filter_map(|from| {
                    rejoin
                        .index
                        .bound
                        .get(from)
                        .map(|to| (from.clone(), to.clone()))
                })
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let frame = Written::Bound {
                identity: Cow::Borrowed(identity),
                pairs: Cow::Owned(pairs),
            };
            let spot = writer.written(&frame)?;
            index.take(frame, spot)?;
        }
        let Some(left) = &rejoin.index.rows else {
            return Ok(());
        };
        let bound = index.bound.clone();
        let mut based = vec![false; left.bases.len()];
        for call in left.calls.iter().flatten() {
            let named = index
                .rows
                .as_ref()
                .is_some_and(|rows| rows.at.contains_key(&call.id));
            if named || rejoin.known.contains(&call.id) || settled.contains(&call.id) {
                continue;
            }
            for &base in &call.bases {
                if !std::mem::replace(&mut based[base], true) {
                    let frame = Self::base_frame(source, &bound, &left.bases[base])?;
                    let spot = writer.written(&frame)?;
                    index.take(frame, spot)?;
                }
            }
            Self::call_frame(source, &bound, call, &mut |frame| {
                let spot = writer.written(&frame)?;
                index.take(frame, spot)
            })?;
            if let Some((framing, _)) = left.framed.get(&call.id) {
                let spot = writer.record(FRAMED, &framing.body(&call.id)?)?;
                index.take_framed(&call.id, framing.clone(), spot);
            }
        }
        Ok(())
    }

    /// The epoch the next file laid takes: past every epoch a header read named.
    const fn next(&self) -> u64 {
        if self.epoch > self.floor {
            self.epoch + 1
        } else {
            self.floor + 1
        }
    }

    fn sealing(&self, place: Place) -> Sealing {
        Sealing {
            cipher: Arc::clone(&self.cipher),
            id: self.id,
            place,
        }
    }

    /// The form of the current file's frames, at `place`.
    fn form(&self, place: Place) -> Form {
        Self::formed(self.version, self.sealing(place))
    }

    /// The form of a kept file's frames: the format of the runs the kept index names.
    fn shelf(&self, file: usize) -> Form {
        Self::formed(self.shelved, self.sealing(Place::Kept(Self::kept(file))))
    }

    fn formed(version: u8, sealing: Sealing) -> Form {
        if seals(version) {
            Form::Sealed(sealing)
        } else {
            Form::Summed
        }
    }

    const fn kept(file: usize) -> u8 {
        if file == 0 { 0 } else { 1 }
    }

    /// Where the current file's frames begin.
    const fn begin(&self) -> u64 {
        (COPY
            + if seals(self.version) {
                SEALED_HEADER
            } else {
                HEADER
            }) as u64
    }

    /// Zeroes what the current file holds past its last frame through `last`, ordered before any
    /// later write, so an append never lands in front of a stale frame that would read as its
    /// successor (docs/spec/storage/outbox.md, Cut).
    fn cut(&self, last: Option<u64>) -> Result<(), StorageError> {
        let Some(last) = last.filter(|&last| last >= self.end) else {
            return Ok(());
        };
        let file = self.files[self.current].as_ref();
        zero(file, self.end, last + 1 - self.end).map_err(io)?;
        file.order().map_err(io)
    }

    /// Appends `frames` at the current file's end as one frame (docs/spec/storage/outbox.md,
    /// Append), and answers where it begins.
    pub(crate) fn append(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.lay_frames(frames, None)
    }

    /// docs/spec/storage/outbox.md, Batch: appends the frames carried for the commit whose batch
    /// is store `store`'s `sequence`, recording `synced`, and the batch, its operations `ops`, as
    /// one frame. A failure answers `Withdrawn` once what it laid is cut, `Indeterminate` when
    /// the cut failed, and keeps the outbox's own error for the store to answer.
    pub(crate) fn batch(
        &mut self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        ops: &[u8],
    ) -> Result<(), lsm::Error> {
        let frames = std::mem::take(&mut self.carried);
        let batch = Batched {
            store: *store,
            sequence,
            synced,
            ops,
        };
        match self.lay_frames(&frames, Some(batch)) {
            Ok(_) => Ok(()),
            Err(error) => {
                let failed = if error.code() == "EMBEDDED_COMMIT_INDETERMINATE" {
                    lsm::Error::Indeterminate
                } else {
                    lsm::Error::Withdrawn
                };
                self.failure = Some(error);
                Err(failed)
            }
        }
    }

    /// The frames the open transaction's commit carries, written with its batch.
    pub(crate) fn carry(&mut self, frames: Vec<Frame>) {
        self.carried = frames;
    }

    /// The frames carried that no batch took: an empty transaction's, which the store writes
    /// alone, or those of a commit that failed before its batch, which it drops.
    pub(crate) fn uncarry(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.carried)
    }

    /// What failed the last batch, once.
    pub(crate) fn failure(&mut self) -> Option<StorageError> {
        self.failure.take()
    }

    /// docs/spec/storage/outbox.md, Batch: hands each batch of store `store` from `from` on to
    /// `apply`, in the order written, the ones below it dead (Recycled). One read forward from
    /// the first. An open whose frames end at a read that failed, or that left a file of calls a
    /// later epoch may name, refuses, the batches past it unread (Left).
    pub(crate) fn replay(
        &mut self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), StorageError> {
        if self.renew == Renew::Relay || self.ahead {
            return Err(unreplayed());
        }
        self.index.retire(*store, from);
        let Some(first) = self
            .index
            .batches
            .front()
            .filter(|_| self.index.store == Some(*store))
        else {
            return Ok(());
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
                    apply(sequence, synced, ops);
                }
            }
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Recycled
    pub(crate) fn retire(&mut self, store: &[u8; 16], floor: u64) {
        self.index.retire(*store, floor);
    }

    /// Makes every frame written so far durable, as the engine's sync of its log asks
    /// (docs/spec/storage/durability.md, Fence).
    pub(crate) fn synced(&mut self) -> Result<(), StorageError> {
        self.written = true;
        self.sync()
    }

    /// Lays `frames`, then `batch` with the store's record when the file names another store
    /// last, as one frame at the current file's end, after compacting the file once its dead bytes
    /// weigh as much as its live ones and a sync has made it the one a power cut keeps; a kept index
    /// waiting to be written goes first, a frame of its own. The write is its last step that can
    /// fail, so a failed append takes nothing into the index (docs/spec/storage/outbox.md,
    /// Withdrawn); what it answers lies past a kept index (Order).
    fn lay_frames(
        &mut self,
        frames: &[Frame],
        batch: Option<Batched<'_>>,
    ) -> Result<u64, StorageError> {
        let empty = frames.is_empty() && batch.is_none();
        if empty && self.naming.is_none() {
            return Ok(self.end);
        }
        if self.version != VERSION {
            return Err(unupgraded());
        }
        if self.end == 0 {
            self.start()?;
        } else {
            self.tidy()?;
        }
        if empty && self.naming.is_none() {
            return Ok(self.end);
        }
        let naming = self.naming.clone();
        let mut staged = Self::staging(frames)?;
        if let Some(batch) = &batch {
            if self.index.store != Some(batch.store) {
                staged.begin(STORE)?;
                staged.piece(Piece::Fixed(batch.store));
                staged.taken.push(Taken::Store(batch.store));
            }
            let mut marks = [0; 16];
            marks[..8].copy_from_slice(&batch.sequence.to_be_bytes());
            marks[8..].copy_from_slice(&batch.synced.to_be_bytes());
            staged.begin(BATCH)?;
            staged.piece(Piece::Fixed(marks));
            staged.piece(Piece::Bytes(batch.ops));
            staged.taken.push(Taken::Batch(batch.sequence));
        }
        let file = Arc::clone(&self.files[self.current]);
        let mut writer = Writer::new(
            file.as_ref(),
            self.end,
            self.sealing(Place::Calls(self.epoch)),
        );
        let named = match &naming {
            Some(kept) => match writer.written(&Written::Kept(Cow::Borrowed(kept))) {
                Ok(spot) => Some(spot),
                Err(error) => return Err(self.withdraw(writer.end(), error)),
            },
            None => None,
        };
        let first = writer.end();
        let laid = match staged
            .lay(&mut writer)
            .and_then(|laid| writer.flush().map(|()| laid))
        {
            Ok(laid) => laid,
            Err(error) => return Err(self.withdraw(writer.end(), error)),
        };
        let end = writer.end();
        self.written = true;
        if let (Some(kept), Some(spot)) = (&naming, named) {
            self.index.take_kept(kept.clone(), spot.weight);
        }
        let (spots, taken, rest) = laid;
        for (taken, spot) in taken.into_iter().zip(spots) {
            self.index.taken(taken, spot)?;
        }
        self.index.dead += rest;
        self.end = end;
        self.held = self.held.max(self.end);
        if naming.is_some() {
            self.named();
        }
        Ok(first)
    }

    fn named(&mut self) {
        self.naming = None;
        self.named = 0;
        for (file, pinned) in self.pinned.iter_mut().enumerate() {
            *pinned |= self.index.kept.names(file);
        }
        for (retired, retiring) in self.retired.iter_mut().zip(&mut self.retiring) {
            *retired |= std::mem::take(retiring);
        }
    }

    pub(crate) const fn naming(&self) -> bool {
        self.naming.is_some()
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn naming_restored(&self) -> usize {
        self.named
    }

    #[cfg(feature = "bench")]
    pub(crate) fn due(&self) -> bool {
        self.end > 0 && self.index.due(self.end)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn probe(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.append(frames)
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(crate) fn tidy(&mut self) -> Result<(), StorageError> {
        if self.version != VERSION {
            return Err(unupgraded());
        }
        if self.end == 0 || self.left || !self.index.due(self.end) {
            return Ok(());
        }
        if self.index.rows.is_none() {
            self.look()?;
            if !self.index.due(self.end) {
                self.index.waits = self.end + self.index.live;
                if !self.holding {
                    self.index.rows = None;
                }
                return Ok(());
            }
        }
        if self.index.live > 0 && !self.durable {
            self.sync()?;
        }
        self.compact(true)
    }

    /// Cuts what a failed write meant to lay from the current file's end to `to`
    /// (docs/spec/storage/outbox.md, Withdrawn): answers `error`, or an indeterminate outcome.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdraw(&mut self, to: u64, error: StorageError) -> StorageError {
        let zeros = to.min(self.held).saturating_sub(self.end);
        let file = self.files[self.current].as_ref();
        let cut = file
            .truncate(self.held)
            .and_then(|()| zero(file, self.end, zeros))
            .and_then(|()| file.sync());
        match cut {
            Ok(()) => {
                self.written = false;
                self.durable = true;
                error
            }
            Err(_) => indeterminate(),
        }
    }

    /// docs/spec/storage/outbox.md, Order: the index keeps the frames, which only an open reads
    /// again.
    pub(crate) fn retract(&mut self, from: u64) -> Result<(), StorageError> {
        let file = self.files[self.current].as_ref();
        zero(file, from, self.end.saturating_sub(from))
            .and_then(|()| file.sync())
            .map_err(|_| indeterminate())
    }

    /// `frames` staged as one frame's records, each call's images whole
    /// (docs/spec/storage/outbox.md, Images).
    fn staging(frames: &[Frame]) -> Result<Staged<'_>, StorageError> {
        let mut staged = Staged::new(frames.len() + 2);
        for frame in frames {
            match frame {
                Frame::Call {
                    id,
                    identity,
                    path,
                    args,
                    inserts,
                    images,
                    receipt,
                } => {
                    staged.begin(CALL)?;
                    call_head(id, identity, path, &mut staged.text);
                    staged.piece(Piece::Bytes(args.as_bytes()));
                    let out = &mut staged.text;
                    call_inserts(inserts, out);
                    out.push('[');
                    for (index, image) in images.iter().enumerate() {
                        if index > 0 {
                            out.push(',');
                        }
                        whole(image, out)?;
                    }
                    out.push(']');
                    if let Some(receipt) = receipt {
                        receipt.payload(out);
                    }
                    out.push('}');
                    staged.taken.push(Taken::Call { id, identity });
                }
                Frame::Settled(ids) => {
                    staged.begin(SETTLED)?;
                    Written::Settled(Cow::Borrowed(ids)).payload(&mut staged.text);
                    staged.taken.push(Taken::Settled(ids));
                }
                Frame::Bound { identity, pairs } => {
                    staged.begin(BOUND)?;
                    Written::Bound {
                        identity: Cow::Borrowed(identity),
                        pairs: Cow::Borrowed(pairs),
                    }
                    .payload(&mut staged.text);
                    staged.taken.push(Taken::Bound(identity, pairs));
                }
                Frame::Framed { id, framing } => {
                    staged.begin(FRAMED)?;
                    staged.piece(Piece::Owned(framing.body(id)?));
                    staged.taken.push(Taken::Framed(id, framing));
                }
            }
        }
        Ok(staged)
    }

    fn look(&mut self) -> Result<(), StorageError> {
        let mut index = Index::scanning();
        index.floor = self.index.floor;
        if self.end > 0 {
            let file = Arc::clone(&self.files[self.current]);
            let form = self.form(Place::Calls(self.epoch));
            let mut reader = Reader::new(file, form, self.begin(), self.end);
            while reader.at() < self.end {
                let Some(frame) = reader.frame()? else {
                    return Err(unreadable("a frame does not read back"));
                };
                index.frame(&frame, &mut |_| {})?;
            }
        }
        self.index.rows = index.rows;
        self.index.live = index.live;
        self.index.dead = index.dead;
        self.index.calls = index.calls;
        self.index.store = index.store;
        self.index.batches = index.batches;
        Ok(())
    }

    fn rows(&mut self) -> Result<&Rows, StorageError> {
        if self.index.rows.is_none() {
            self.look()?;
        }
        self.holding = true;
        self.index
            .rows
            .as_ref()
            .ok_or_else(|| unreadable("a look left no rows"))
    }

    /// docs/spec/storage/outbox.md, Index
    pub(crate) fn release(&mut self) {
        self.holding = false;
        self.index.rows = None;
    }

    /// Makes the current file hold a header of the next epoch and nothing else.
    fn start(&mut self) -> Result<(), StorageError> {
        self.epoch = self.next();
        self.region = (0, lsm::Running::new().finish());
        let header = Header::new(&self.cipher, self.id, self.epoch, self.region, self.left);
        let mut bytes = vec![0; FRAMES + 2 * RESERVE];
        bytes[..SEALED_HEADER].copy_from_slice(&header.bytes);
        bytes[COPY..FRAMES].copy_from_slice(&header.bytes);
        let file = &self.files[self.current];
        file.truncate(0).map_err(io)?;
        file.write(0, &bytes).map_err(io)?;
        self.end = FRAMES as u64;
        self.held = bytes.len() as u64;
        self.written = true;
        Ok(())
    }

    /// Whether the current file holds fewer than [`RESERVE`] bytes of zeros past its last frame.
    pub(crate) const fn reserving(&self) -> bool {
        self.end > 0 && self.held - self.end < RESERVE as u64
    }

    /// Writes [`RESERVE`] bytes of zeros past what the current file holds, in one write, as the
    /// log's step writes its own (docs/spec/storage/maintenance.md, Growth). Zeros never read as
    /// a frame, so they need no sync. Answers the bytes it wrote.
    pub(crate) fn reserve(&mut self) -> Result<u64, StorageError> {
        if !self.reserving() {
            return Ok(0);
        }
        self.files[self.current]
            .write(self.held, &vec![0; RESERVE])
            .map_err(io)?;
        self.held += RESERVE as u64;
        Ok(RESERVE as u64)
    }

    /// Writes the live calls, each after the bases it stands on and every binding applied, and
    /// the kept index, as the region of the other file under the next epoch, a piece at a time,
    /// which then is the current one; a partition left of format 6 or 7 is first read again when
    /// `retry`. The file left keeps everything it held, for a power cut before the next sync to
    /// fall back to.
    fn compact(&mut self, retry: bool) -> Result<(), StorageError> {
        if self.shelved != VERSION {
            return Err(unupgraded());
        }
        let kept = self
            .naming
            .clone()
            .unwrap_or_else(|| self.index.kept.clone());
        let leaving = !kept.left.is_empty();
        let rebound = if retry && leaving {
            self.unleave(kept, None).map(|(kept, _)| kept)
        } else {
            Ok(kept)
        }
        .and_then(|kept| {
            Ok(match self.rebind(&kept)? {
                Some(rebound) => rebound,
                None => (kept, Vec::new()),
            })
        });
        let (kept, unbound) = match rebound {
            Ok(rebound) => rebound,
            Err(error) => {
                if !self.holding {
                    self.index.rows = None;
                }
                return Err(error);
            }
        };
        let (kept, moved) = self.reclaim(kept);
        let other = 1 - self.current;
        let file = Arc::clone(&self.files[other]);
        let laid = self.lay(file.as_ref(), &kept, &unbound);
        let (index, region, sum) = match laid {
            Ok(laid) => laid,
            Err(error) => {
                if !self.holding {
                    self.index.rows = None;
                }
                if let Some(from) = moved {
                    self.retired[1 - from] = true;
                }
                return Err(match file.truncate(0).and_then(|()| file.sync()) {
                    Ok(()) => error,
                    Err(_) => indeterminate(),
                });
            }
        };
        self.index = index;
        if !self.holding {
            self.index.rows = None;
        }
        self.current = other;
        if self.earlier == Some(other) {
            self.earlier = None;
        }
        self.epoch = self.next();
        self.region = (region, sum);
        self.version = VERSION;
        self.end = FRAMES as u64 + region;
        self.held = self.end + 2 * RESERVE as u64;
        if let Some(from) = moved {
            self.retiring[from] = true;
        }
        if leaving && kept.left.is_empty() {
            self.retiring[1 - kept.file] = true;
        }
        self.named();
        self.written = true;
        self.durable = false;
        Ok(())
    }

    /// Lays the region into `file`: the live calls and their bases, the renames of each partition
    /// `unbound` names, whose kept rows no rewrite read (docs/spec/storage/outbox.md, Renames),
    /// then the kept index.
    fn lay(
        &self,
        file: &dyn lsm::File,
        kept: &Kept,
        unbound: &[String],
    ) -> Result<(Index, u64, u32), StorageError> {
        let held = self
            .index
            .rows
            .as_ref()
            .ok_or_else(|| unreadable("a compaction without its rows"))?;
        file.truncate(0).map_err(io)?;
        let epoch = self.next();
        let mut writer = Writer::new(file, FRAMES as u64, self.sealing(Place::Calls(epoch)));
        writer.sum = Some(lsm::Running::new());
        let mut index = Index::scanning();
        index.floor = self.index.floor;
        let mut rows = Laying::new(held.bases.len());
        let here = self.here();
        if let (Some(store), false) = (self.index.store, self.index.batches.is_empty()) {
            let spot = writer.record(STORE, &store)?;
            index.store = Some(store);
            index.dead += spot.weight;
            for batch in &self.index.batches {
                let body = Self::read_at(&here, batch.spot)?;
                let spot = writer.record(BATCH, &body)?;
                index.take_batch(batch.sequence, spot);
            }
        }
        for call in held.calls.iter().flatten() {
            for &base in &call.bases {
                let row = rows.row(base, held, &self.index.bound);
                if rows.newest[row] != Some(base) {
                    rows.newest[row] = Some(base);
                    let frame = Self::base_frame(&here, &self.index.bound, &held.bases[base])?;
                    let spot = writer.written(&frame)?;
                    index.take(frame, spot)?;
                }
            }
            Self::call_frame(&here, &self.index.bound, call, &mut |frame| {
                let spot = writer.written(&frame)?;
                index.take(frame, spot)
            })?;
            if let Some((framing, _)) = held.framed.get(&call.id) {
                let spot = writer.record(FRAMED, &framing.body(&call.id)?)?;
                index.take_framed(&call.id, framing.clone(), spot);
            }
        }
        for identity in unbound {
            let pairs: Vec<(String, String)> = self
                .index
                .renamed
                .get(identity)
                .into_iter()
                .flatten()
                .filter_map(|from| {
                    self.index
                        .bound
                        .get(from)
                        .map(|to| (from.clone(), to.clone()))
                })
                .collect();
            if pairs.is_empty() {
                continue;
            }
            let frame = Written::Bound {
                identity: Cow::Borrowed(identity),
                pairs: Cow::Owned(pairs),
            };
            let spot = writer.written(&frame)?;
            index.take(frame, spot)?;
        }
        if kept.any() {
            let frame = Written::Kept(Cow::Borrowed(kept));
            let spot = writer.written(&frame)?;
            index.take(frame, spot)?;
        } else {
            index.kept.file = kept.file;
        }
        let end = writer.end();
        // Two reserves, as a header's, land before the region's last piece, the farther first, so
        // the file grows once to its size and the region's first append calls for no third.
        zero(file, end + RESERVE as u64, RESERVE as u64).map_err(io)?;
        zero(file, end, RESERVE as u64).map_err(io)?;
        writer.flush()?;
        let region = end - FRAMES as u64;
        let sum = writer.sum.as_ref().map_or_default(lsm::Running::finish);
        let header = Header::new(&self.cipher, self.id, epoch, (region, sum), self.left);
        header.write(file).map_err(io)?;
        Ok((index, region, sum))
    }

    /// The current file of calls and the form of its frames.
    fn here(&self) -> (Arc<dyn lsm::File>, Form) {
        (
            Arc::clone(&self.files[self.current]),
            self.form(Place::Calls(self.epoch)),
        )
    }

    /// The body of the record lying at `spot` in `source`, its frame opened.
    fn read_at(
        (file, form): &(Arc<dyn lsm::File>, Form),
        spot: Spot,
    ) -> Result<Vec<u8>, StorageError> {
        let (file, form) = (Arc::clone(file), form.clone());
        let (head, tail) = (form.head(), form.tail());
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

    fn base_value(
        source: &(Arc<dyn lsm::File>, Form),
        base: &Base,
    ) -> Result<Object, StorageError> {
        let bytes = Self::read_at(source, base.spot)?;
        match Written::decode(&bytes)? {
            Written::Base { value, .. } => Ok(value),
            _ => Err(unreadable("a base's frame holds another kind")),
        }
    }

    /// The base frame `base` is, its row and value read through every rename.
    fn base_frame(
        source: &(Arc<dyn lsm::File>, Form),
        bound: &FxHashMap<String, String>,
        base: &Base,
    ) -> Result<Written<'static>, StorageError> {
        let mut value = Self::base_value(source, base)?;
        let (identity, table, row) = &base.row;
        if !bound.is_empty() {
            for field in value.values_mut() {
                rename(field, bound);
            }
        }
        Ok(Written::Base {
            identity: Cow::Owned(identity.clone()),
            table: Cow::Owned(table.clone()),
            row: Cow::Owned(resolve(bound, row).to_owned()),
            value,
        })
    }

    fn call_frame(
        source: &(Arc<dyn lsm::File>, Form),
        bound: &FxHashMap<String, String>,
        call: &Call,
        work: &mut dyn FnMut(Written<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let bytes = Self::read_at(source, call.spot)?;
        let Written::Call {
            id,
            identity,
            path,
            args,
            inserts,
            images,
            receipt,
        } = Written::decode(&bytes)?
        else {
            return Err(unreadable("a call's frame holds another kind"));
        };
        if bound.is_empty() {
            return work(Written::Call {
                id,
                identity,
                path,
                args,
                inserts,
                images,
                receipt,
            });
        }
        let mut value = json::value(&args)?;
        rename(&mut value, bound);
        let mut written = String::with_capacity(args.len());
        json::write(&value, &mut written);
        drop(value);
        let frame = Written::Call {
            id: Cow::Owned(id.into_owned()),
            identity: Cow::Owned(identity.into_owned()),
            path: Cow::Owned(path.into_owned()),
            args: Cow::Owned(written),
            inserts: inserts
                .iter()
                .map(|(table, row)| (table.clone(), resolve(bound, row).to_owned()))
                .collect(),
            images: Cow::Owned(renamed(&images, bound)?),
            receipt: receipt
                .map(|receipt| renamed_receipt(&receipt, bound).map(Cow::Owned))
                .transpose()?,
        };
        drop(bytes);
        work(frame)
    }

    /// The kept index `kept` with the rows of each partition renames were bound in since the
    /// region written again at the end of its kept file, read through them, and the partitions
    /// whose rows no read could make, which keep their runs and their renames; `None` when no
    /// partition holds any (docs/spec/storage/outbox.md, Renames).
    fn rebind(&mut self, kept: &Kept) -> Result<Option<(Kept, Vec<String>)>, StorageError> {
        let bound = &self.index.bound;
        let renamed = &self.index.renamed;
        let mut partitions: Vec<&str> = kept
            .runs
            .iter()
            .chain(&kept.left)
            .filter(|run| renamed.contains_key(&run.identity))
            .map(|run| run.identity.as_str())
            .collect();
        if bound.is_empty() || partitions.is_empty() {
            return Ok(None);
        }
        partitions.sort_unstable();
        partitions.dedup();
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
            let rewritten = !kept.left.iter().any(|run| run.identity == identity)
                && Self::rewritten(
                    Items::new(
                        Arc::clone(&source),
                        self.shelf(kept.file),
                        own().map(|run| (run.at, run.length)).collect(),
                        identity,
                    ),
                    bound,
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
                left: kept.left.clone(),
            },
            unbound,
        )))
    }

    /// Writes the rows `items` reads again at `writer`'s end through `bound`, and pushes to `runs`
    /// the run they make, each file's extent and each damaged extent, none joined to another
    /// (docs/spec/storage/outbox.md, Damaged); answers false, pushing nothing, once a read fails.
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

    fn kept_now(&self) -> &Kept {
        self.naming.as_ref().unwrap_or(&self.index.kept)
    }

    pub(crate) fn items(&self, identity: &str) -> Option<Items> {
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
    pub(crate) fn latest(&self, identity: &str) -> Result<Latest, StorageError> {
        let mut latest = Latest::default();
        let Some(mut items) = self.items(identity) else {
            return Ok(latest);
        };
        items.whole = false;
        while let Some(keep) = items.next()? {
            if let Keep::Row { table, id, .. } = keep {
                latest.insert((table, id), items.done()?.0);
            }
        }
        Ok(latest)
    }

    pub(crate) fn rename(&self, value: &mut Value) {
        if !self.index.bound.is_empty() {
            rename(value, &self.index.bound);
        }
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn keep_begin(&mut self) -> Result<(), StorageError> {
        if self.version != VERSION {
            return Err(unupgraded());
        }
        self.keeping.clear();
        self.unkept = None;
        if self.naming.is_some() {
            self.append(&[])?;
        }
        self.tidy()?;
        if self.index.kept.runs.is_empty() {
            for (file, retired) in self.retired.iter_mut().enumerate() {
                *retired |= !self.index.kept.names(file);
            }
        }
        if self.retired.contains(&true) {
            self.sync()?;
        }
        let file = self.index.kept.file;
        self.retired[file] = false;
        Ok(())
    }

    pub(crate) fn keep_rows(
        &mut self,
        identity: &str,
        table: &str,
        rows: &[(String, Object)],
    ) -> Result<(), StorageError> {
        let file = self.index.kept.file;
        let mut writer = Writer::new(
            self.shelves[file].as_ref(),
            self.filled[file],
            self.sealing(Place::Kept(Self::kept(file))),
        );
        let from = writer.end();
        for (id, value) in rows {
            writer.plain(&mut |out| {
                row_payload(identity, table, id, out, &mut |out| {
                    json::write_object(value, out);
                });
            })?;
        }
        writer.flush()?;
        self.filled[file] = writer.end();
        extend(&mut self.keeping, identity, from, writer.end() - from);
        Ok(())
    }

    /// Writes `file` of `identity`'s partition at the end of the kept file, its bytes after it as
    /// the chunks `chunks` appends to a buffer of [`HEAD`] bytes, one at a time, until it answers
    /// false: a chunk held at once, never the file.
    pub(crate) fn keep_file(
        &mut self,
        identity: &str,
        file: &Filed<'_>,
        chunks: &mut dyn FnMut(&mut Vec<u8>) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let into = self.index.kept.file;
        let mut writer = Writer::new(
            self.shelves[into].as_ref(),
            self.filled[into],
            self.sealing(Place::Kept(Self::kept(into))),
        );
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
            return Err(StorageError::Invariant(
                "a kept file's bytes are not its size".to_owned(),
            ));
        }
        self.filled[into] = writer.end();
        extend(&mut self.keeping, identity, from, writer.end() - from);
        Ok(())
    }

    /// Ends a keep: what it wrote is ordered, and the kept index naming it with every run held
    /// before is appended, unsynced: the caller's fence makes them durable.
    pub(crate) fn keep_end(&mut self) -> Result<(), StorageError> {
        if self.keeping.is_empty() {
            return Ok(());
        }
        let file = self.index.kept.file;
        self.shelves[file].order().map_err(io)?;
        let before = self.index.kept.clone();
        let mut kept = before.clone();
        kept.runs.append(&mut self.keeping);
        sorted(&mut kept.runs);
        self.naming = Some(kept);
        if let Err(error) = self.append(&[]) {
            self.naming = None;
            return Err(error);
        }
        self.unkept = Some(before);
        Ok(())
    }

    /// A keep that failed takes nothing: what it wrote is dead, and an index it appended waits to
    /// be written over by the one before it, which answers whether one waits.
    pub(crate) fn unkeep(&mut self) -> bool {
        self.keeping.clear();
        self.unkept.take().is_some_and(|before| {
            self.naming = Some(before);
            true
        })
    }

    /// docs/spec/storage/outbox.md, Restored and Compact: the extents `restored` leave the kept
    /// index of `identity`'s partition, which waits to be written.
    pub(crate) fn shelve(&mut self, identity: &str, restored: &[(u64, u64)]) {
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
        let kept = Kept {
            file: kept.file,
            runs,
            left: kept.left,
        };
        if kept.runs.is_empty() {
            for (file, retiring) in self.retiring.iter_mut().enumerate() {
                *retiring |= !kept.names(file);
            }
            self.naming = Some(kept);
            return;
        }
        let (kept, moved) = self.reclaim(kept);
        if let Some(from) = moved {
            self.retiring[from] = true;
        }
        self.naming = Some(kept);
    }

    /// docs/spec/storage/outbox.md, Compact: a partition left of format 6 or 7 keeps the other
    /// kept file, so no move overwrites it.
    fn reclaim(&mut self, kept: Kept) -> (Kept, Option<usize>) {
        let live: u64 = kept.runs.iter().map(|run| run.length).sum();
        let from = kept.file;
        if !kept.left.is_empty()
            || self.left
            || self.pinned[1 - from]
            || self.filled[from].saturating_sub(live) < live.max(RESERVE as u64)
        {
            return (kept, None);
        }
        if let Ok(moved) = self.move_runs(&kept, false) {
            (moved, Some(from))
        } else {
            self.retired[1 - from] = true;
            (kept, None)
        }
    }

    /// Copies the runs `kept` names to the other kept file, each partition's together, each frame
    /// sealed again at its new place (docs/spec/storage/outbox.md, Frame, Damaged). A read that
    /// fails fails the move, which leaves the runs where they lie, or when `leaving` leaves that
    /// partition's runs where they lie, named left (Shelved).
    fn move_runs(&mut self, kept: &Kept, leaving: bool) -> Result<Kept, StorageError> {
        let from = kept.file;
        let to = 1 - from;
        let mut runs = kept.runs.clone();
        sorted(&mut runs);
        let (source, target) = (
            Arc::clone(&self.shelves[from]),
            Arc::clone(&self.shelves[to]),
        );
        target.truncate(0).map_err(io)?;
        self.retired[to] = false;
        self.retiring[to] = false;
        self.filled[to] = 0;
        let mut reader = Reader::new(Arc::clone(&source), self.shelf(from), 0, 0);
        let into = Self::kept(to);
        let mut writer = Writer::new(target.as_ref(), 0, self.sealing(Place::Kept(into)));
        let mut piece = Vec::new();
        let (mut moved, mut left) = (Vec::with_capacity(runs.len()), Vec::new());
        for partition in runs.chunk_by(|one, two| one.identity == two.identity) {
            let (begin, from) = (moved.len(), writer.end());
            let copied = copy(
                &mut reader,
                source.as_ref(),
                partition,
                &mut writer,
                into,
                &mut piece,
                &mut moved,
            )?;
            if let Err(error) = copied {
                if !leaving {
                    return Err(error);
                }
                moved.truncate(begin);
                writer.rewind(from);
                left.extend_from_slice(partition);
            }
        }
        writer.flush()?;
        target.order().map_err(io)?;
        self.filled[to] = writer.end();
        Ok(Kept {
            file: to,
            runs: moved,
            left,
        })
    }

    /// docs/spec/storage/outbox.md, Shelved: moves each partition `kept` leaves of format 6 or 7,
    /// or only `identity`'s, then its runs in the kept file the index names, to that file's end,
    /// each frame sealed again; a partition a read fails in stays left, and the first such failure
    /// is answered beside the index.
    fn unleave(
        &mut self,
        mut kept: Kept,
        identity: Option<&str>,
    ) -> Result<(Kept, Option<StorageError>), StorageError> {
        let mut left = std::mem::take(&mut kept.left);
        sorted(&mut left);
        let (into, from) = (kept.file, 1 - kept.file);
        let (source, target) = (
            Arc::clone(&self.shelves[from]),
            Arc::clone(&self.shelves[into]),
        );
        let mut summed = Reader::new(Arc::clone(&source), Form::Summed, 0, 0);
        let mut sealed = Reader::new(Arc::clone(&target), self.shelf(into), 0, 0);
        let place = Self::kept(into);
        let mut writer = Writer::new(
            target.as_ref(),
            self.filled[into],
            self.sealing(Place::Kept(place)),
        );
        let mut piece = Vec::new();
        let (mut stays, mut unread) = (Vec::new(), None);
        for partition in left.chunk_by(|one, two| one.identity == two.identity) {
            let named = partition[0].identity.as_str();
            if identity.is_some_and(|identity| identity != named) {
                stays.extend_from_slice(partition);
                continue;
            }
            let own: Vec<Run> = kept
                .runs
                .iter()
                .filter(|run| run.identity == named)
                .cloned()
                .collect();
            let mut moved = Vec::new();
            let from = writer.end();
            let mut copied = copy(
                &mut summed,
                source.as_ref(),
                partition,
                &mut writer,
                place,
                &mut piece,
                &mut moved,
            )?;
            if copied.is_ok() {
                copied = copy(
                    &mut sealed,
                    target.as_ref(),
                    &own,
                    &mut writer,
                    place,
                    &mut piece,
                    &mut moved,
                )?;
            }
            match copied {
                Ok(()) => {
                    kept.runs.retain(|run| run.identity != named);
                    kept.runs.append(&mut moved);
                }
                Err(error) => {
                    writer.rewind(from);
                    stays.extend_from_slice(partition);
                    unread.get_or_insert(error);
                }
            }
        }
        writer.flush()?;
        if writer.end() > self.filled[into] {
            target.order().map_err(io)?;
            self.filled[into] = writer.end();
        }
        sorted(&mut kept.runs);
        kept.left = stays;
        Ok((kept, unread))
    }

    /// docs/spec/storage/outbox.md, Shelved: moves `identity`'s partition, when left of format 6
    /// or 7, before its restore reads it, the index naming it waiting to be written; one whose
    /// read fails fails the restore.
    pub(crate) fn unleft(&mut self, identity: &str) -> Result<(), StorageError> {
        let kept = self.kept_now();
        if !kept.left.iter().any(|run| run.identity == identity) {
            return Ok(());
        }
        let (from, kept) = (1 - kept.file, kept.clone());
        let (moved, unread) = self.unleave(kept, Some(identity))?;
        if let Some(error) = unread {
            return Err(error);
        }
        if moved.left.is_empty() {
            self.retiring[from] = true;
        }
        self.naming = Some(moved);
        Ok(())
    }

    /// Makes every frame written so far durable, then empties the kept files retired.
    pub(crate) fn sync(&mut self) -> Result<(), StorageError> {
        if self.written {
            self.files[self.current]
                .sync()
                .map_err(|_| indeterminate())?;
            self.written = false;
        }
        self.fenced();
        self.empty(|file| file.sync());
        Ok(())
    }

    /// Empties the kept files retired and the earlier file of calls, which `durable` makes so
    /// once the current file is (docs/spec/storage/outbox.md, Key); one that fails waits for the
    /// next.
    fn empty(&mut self, durable: fn(&dyn lsm::File) -> Result<(), lsm::Error>) {
        for (file, retired) in self.retired.iter_mut().enumerate() {
            if *retired && !self.left && self.shelves[file].truncate(0).is_ok() {
                *retired = false;
                self.filled[file] = 0;
            }
        }
        let Some(file) = self.earlier.filter(|&file| file != self.current) else {
            return;
        };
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
            self.earlier = None;
        }
    }

    /// Orders every frame written so far before every later write, for a fence whose sync of the
    /// log follows at once and makes them durable: on Apple a barrier the log's full sync
    /// flushes, rather than a second flush of the device's cache; the first after an open that
    /// found an earlier file of calls empties it. Answers whether it ordered anything, which the
    /// log's sync then owes.
    pub(crate) fn order(&mut self) -> Result<bool, StorageError> {
        let mut written = self.written;
        if written {
            self.files[self.current]
                .order()
                .map_err(|_| indeterminate())?;
            self.written = false;
        }
        self.fenced();
        if self.earlier.is_some() || self.retired.contains(&true) {
            written |= self.earlier.is_some();
            self.empty(|file| file.order());
        }
        Ok(written)
    }

    /// Whether a fence owes the outbox a sync: frames written since the last, or files to empty
    /// once one makes the current file durable.
    pub(crate) fn owes(&self) -> bool {
        self.written || self.earlier.is_some() || self.retired.contains(&true)
    }

    fn fenced(&mut self) {
        self.durable = true;
        self.pinned = [self.index.kept.names(0), self.index.kept.names(1)];
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn position(&self) -> (u64, u64) {
        (self.epoch, self.end)
    }

    #[cfg(feature = "bench")]
    pub(crate) fn calls(&mut self) -> Result<Vec<(String, String)>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .map(|call| (call.id.clone(), call.identity.clone()))
            .collect())
    }

    /// Whether the outbox holds `id` live.
    pub(crate) fn holds(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.rows()?.at.contains_key(id))
    }

    /// Only a carry queues a call already written.
    pub(crate) fn carrying(&self, id: &str) -> bool {
        self.index
            .rows
            .as_ref()
            .is_some_and(|rows| rows.at.contains_key(id))
    }

    /// The live calls of `identity`'s partition, in the order they were written.
    pub(crate) fn ids(&mut self, identity: &str) -> Result<Vec<String>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .filter(|call| call.identity == identity)
            .map(|call| call.id.clone())
            .collect())
    }

    /// The live call `id`, read whole, its arguments and images read through every binding and
    /// each image rebuilt from its row's base.
    pub(crate) fn read(&mut self, id: &str) -> Result<Option<Carried>, StorageError> {
        self.rows()?;
        let Some(rows) = &self.index.rows else {
            return Ok(None);
        };
        let Some(call) = rows
            .at
            .get(id)
            .and_then(|&index| rows.calls[index].as_ref())
        else {
            return Ok(None);
        };
        let mut carried = None;
        let here = self.here();
        Self::call_frame(&here, &self.index.bound, call, &mut |frame| {
            let Written::Call {
                id,
                path,
                args,
                inserts,
                images,
                receipt,
                ..
            } = frame
            else {
                return Err(unreadable("a call's frame holds another kind"));
            };
            carried = Some(Carried {
                id: id.into_owned(),
                path: path.into_owned(),
                args: json::value(&args)?,
                inserts: inserts.into_owned(),
                images: self.images(rows, call, &images)?,
                receipt: receipt.map(|receipt| received(&receipt)).transpose()?,
                framing: rows
                    .framed
                    .get(&call.id)
                    .map(|(framing, _)| framing.clone()),
            });
            Ok(())
        })?;
        Ok(carried)
    }

    /// The images `images` spells, each written row's rebuilt from the base `call` stands on.
    fn images(&self, rows: &Rows, call: &Call, images: &str) -> Result<Vec<Image>, StorageError> {
        let here = self.here();
        let mut bases = call.bases.iter();
        json::array(images)?
            .into_iter()
            .map(|item| {
                let parts = json::array(item.get())?;
                let (table, row_id) = match (parts.first(), parts.get(1)) {
                    (Some(table), Some(row)) => (string(table.get())?, string(row.get())?),
                    _ => return Err(shapeless()),
                };
                let (time, whole) = match parts.as_slice() {
                    [_, _] => return Ok(Image::Deleted { table, row_id }),
                    [_, _, time, value] => {
                        let Value::Object(whole) = json::value(value.get())? else {
                            return Err(shapeless());
                        };
                        (time, whole)
                    }
                    [_, _, time, set, unset] => {
                        let base = bases.next().ok_or_else(shapeless)?;
                        let mut whole = Self::base_value(&here, &rows.bases[*base])?;
                        for field in json::array(unset.get())? {
                            whole.remove(&string(field.get())?);
                        }
                        let Value::Object(set) = json::value(set.get())? else {
                            return Err(shapeless());
                        };
                        for (field, value) in set {
                            whole.insert(field, value);
                        }
                        (time, whole)
                    }
                    _ => return Err(shapeless()),
                };
                let json::Json::Number(time) = json::read(time.get())? else {
                    return Err(shapeless());
                };
                let mut value = Value::Object(whole);
                rename(&mut value, &self.index.bound);
                Ok(Image::Value {
                    table,
                    row_id,
                    value,
                    collaborative: Vec::new(),
                    creation_time: time.as_f64().ok_or_else(shapeless)?,
                })
            })
            .collect()
    }
}

/// docs/spec/storage/outbox.md, Damaged
#[derive(Default)]
pub struct Restored {
    pub written: usize,
    pub damaged: usize,
}

impl Restored {
    /// What the core's trace reports of the damaged items, which refuse nothing.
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

/// A call the outbox holds, read back whole.
pub struct Carried {
    pub id: String,
    pub path: String,
    pub args: Value,
    pub inserts: Vec<(String, String)>,
    /// The rows its run wrote, as `[table, row, creationTime, value]`, or `[table, row]` for a
    /// row it deleted.
    pub images: Vec<Image>,
    /// The receipt its client awaits: the client, its mutation id and the value its run returned.
    pub receipt: Option<(String, String, Value)>,
    /// The identity its frame took on a peer link (docs/spec/storage/outbox.md, Framed).
    pub framing: Option<Framing>,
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

/// Orders `runs` by partition, then place, joining none: a run may end in bytes whose length
/// cannot be trusted, which never reach into the next (docs/spec/storage/outbox.md, Damaged).
fn sorted(runs: &mut [Run]) {
    runs.sort_unstable_by(|one, two| (&one.identity, one.at).cmp(&(&two.identity, two.at)));
}

/// Copies `runs` of `source`, read through `reader`, to `writer` in kept file `into`, each frame
/// sealed again, each that does not hold carried at its length, and the rest of a run whose length
/// cannot be trusted in frames of at most a piece, extending `moved` by what it wrote of each run
/// (docs/spec/storage/outbox.md, Frame, Damaged). A read that fails answers `Ok(Err)`.
fn copy(
    reader: &mut Reader,
    source: &dyn lsm::File,
    runs: &[Run],
    writer: &mut Writer<'_>,
    into: u8,
    piece: &mut Vec<u8>,
    moved: &mut Vec<Run>,
) -> Result<Result<(), StorageError>, StorageError> {
    let (lead, around) = (reader.form.head(), reader.form.head() + reader.form.tail());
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

/// Pushes to `out` what of `run` lies outside every extent of `restored`, which is sorted.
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

/// The frames an append writes, as text: where each begins, the arguments written from where they
/// lie, what each takes into the index once written, and the bases it writes, by row.
/// Where each frame an append laid lies and its length, and what each takes into the index.
/// A batch the engine hands its journal: its store, sequence, synced mark and operations.
#[derive(Clone, Copy)]
struct Batched<'a> {
    store: [u8; 16],
    sequence: u64,
    synced: u64,
    ops: &'a [u8],
}

/// What a staged record's body takes beside its JSON text.
enum Piece<'a> {
    Head([u8; RECORD]),
    Fixed([u8; 16]),
    Owned(Vec<u8>),
    Bytes(&'a [u8]),
}

impl Piece<'_> {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Head(bytes) => bytes,
            Self::Fixed(bytes) => bytes,
            Self::Owned(bytes) => bytes,
            Self::Bytes(bytes) => bytes,
        }
    }
}

/// The records of one frame an append lays: their JSON text, and each piece at its place in it.
struct Staged<'a> {
    text: String,
    pieces: Vec<(usize, Piece<'a>)>,
    /// Where each record's body begins in the payload, and its length.
    records: Vec<(usize, usize)>,
    taken: Vec<Taken<'a>>,
    /// The open record: its head's piece, where its text begins, and the pieces' bytes before it.
    open: Option<(usize, usize, usize)>,
    spliced: usize,
}

impl<'a> Staged<'a> {
    fn new(count: usize) -> Self {
        Self {
            text: String::new(),
            pieces: Vec::with_capacity(2 * count),
            records: Vec::with_capacity(count),
            taken: Vec::with_capacity(count),
            open: None,
            spliced: 0,
        }
    }

    /// Ends the open record, then opens one of `kind`.
    fn begin(&mut self, kind: u8) -> Result<(), StorageError> {
        self.end()?;
        let at = self.text.len();
        self.piece(Piece::Head([kind, 0, 0, 0, 0]));
        self.open = Some((self.pieces.len() - 1, at, self.spliced));
        Ok(())
    }

    fn piece(&mut self, piece: Piece<'a>) {
        self.spliced += piece.bytes().len();
        self.pieces.push((self.text.len(), piece));
    }

    fn end(&mut self) -> Result<(), StorageError> {
        let Some((head, at, spliced)) = self.open.take() else {
            return Ok(());
        };
        let size = self.text.len() - at + self.spliced - spliced;
        let length = u32::try_from(size).map_err(|_| oversized())?;
        if let Some((_, Piece::Head(bytes))) = self.pieces.get_mut(head) {
            bytes[1..].copy_from_slice(&length.to_be_bytes());
        }
        self.records.push((at + spliced, size));
        Ok(())
    }

    /// Lays the staged records through `writer` as one frame: where each lies, what each takes
    /// into the index, and the frame's bytes no record weighs. Nothing staged lays nothing.
    fn lay(mut self, writer: &mut Writer<'_>) -> Result<Lay<'a>, StorageError> {
        self.end()?;
        if self.records.is_empty() {
            return Ok((Vec::new(), Vec::new(), 0));
        }
        let splices: Vec<(usize, &[u8])> = self
            .pieces
            .iter()
            .map(|(at, piece)| (*at, piece.bytes()))
            .collect();
        let (at, length) = writer.laid(self.text.as_bytes(), &splices)?;
        let whole = self.records.len() == 1;
        let mut weights = 0;
        let spots = self
            .records
            .iter()
            .map(|&(from, size)| {
                let weight = if whole {
                    length
                } else {
                    (RECORD + size) as u64
                };
                weights += weight;
                Spot {
                    at,
                    length,
                    from,
                    size,
                    weight,
                }
            })
            .collect();
        Ok((spots, self.taken, length.saturating_sub(weights)))
    }
}

type Lay<'a> = (Vec<Spot>, Vec<Taken<'a>>, u64);

/// What an append takes into the index for one record it wrote.
#[derive(Clone, Copy)]
enum Taken<'a> {
    Call { id: &'a str, identity: &'a str },
    Settled(&'a [String]),
    Bound(&'a str, &'a [(String, String)]),
    Framed(&'a str, &'a Framing),
    Store([u8; 16]),
    Batch(u64),
}

/// Writes `image` whole: `[table, row, creationTime, value]`, or `[table, row]` for a row its
/// write deleted (docs/spec/storage/outbox.md, Images).
fn whole(image: &Image, out: &mut String) -> Result<(), StorageError> {
    match image {
        Image::Deleted { table, row_id } => {
            out.push('[');
            json::write_text(table, out);
            out.push(',');
            json::write_text(row_id, out);
            out.push(']');
        }
        Image::Value {
            table,
            row_id,
            value: value @ Value::Object(_),
            creation_time,
            ..
        } => {
            out.push('[');
            json::write_text(table, out);
            out.push(',');
            json::write_text(row_id, out);
            out.push(',');
            json::write(&Value::Float64(*creation_time), out);
            out.push(',');
            json::write(value, out);
            out.push(']');
        }
        Image::Value { .. } => {
            return Err(StorageError::Invariant(
                "an image's value is not an object".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Each row a call's `images` text names, by table and id, and whether its image is what the
/// write changed against the row's base rather than whole or a deletion.
fn rows(images: &str) -> Result<Vec<(String, String, bool)>, StorageError> {
    json::array(images)?
        .into_iter()
        .map(|item| {
            let parts = json::array(item.get())?;
            match parts.as_slice() {
                [table, row] | [table, row, _, _] => {
                    Ok((string(table.get())?, string(row.get())?, false))
                }
                [table, row, _, _, _] => Ok((string(table.get())?, string(row.get())?, true)),
                _ => Err(shapeless()),
            }
        })
        .collect()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn shapeless() -> StorageError {
    unreadable(
        "an image is not [table, row], [table, row, time, value] or [table, row, time, set, unset]",
    )
}

/// A call's `images` text with each row and every id its values name read through `names`.
/// A receipt's `[owner, mutation, result]` text, its result read through `names`.
fn renamed_receipt(
    receipt: &str,
    names: &FxHashMap<String, String>,
) -> Result<String, StorageError> {
    let (owner, mutation, mut result) = received(receipt)?;
    rename(&mut result, names);
    let mut out = String::with_capacity(receipt.len());
    out.push('[');
    json::write_text(&owner, &mut out);
    out.push(',');
    json::write_text(&mutation, &mut out);
    out.push(',');
    json::write(&result, &mut out);
    out.push(']');
    Ok(out)
}

fn received(receipt: &str) -> Result<(String, String, Value), StorageError> {
    let parts = json::array(receipt)?;
    let [owner, mutation, result] = parts.as_slice() else {
        return Err(unreadable("a receipt is not [owner, mutation, result]"));
    };
    Ok((
        string(owner.get())?,
        string(mutation.get())?,
        json::value(result.get())?,
    ))
}

fn renamed(images: &str, names: &FxHashMap<String, String>) -> Result<String, StorageError> {
    let mut out = String::from("[");
    for (index, item) in json::array(images)?.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let parts = json::array(item.get())?;
        out.push('[');
        for (at, part) in parts.iter().enumerate() {
            if at > 0 {
                out.push(',');
            }
            match at {
                1 => json::write_text(resolve(names, &string(part.get())?), &mut out),
                3 => {
                    let mut value = json::value(part.get())?;
                    rename(&mut value, names);
                    json::write(&value, &mut out);
                }
                _ => out.push_str(part.get()),
            }
        }
        out.push(']');
    }
    out.push(']');
    Ok(out)
}

/// What `id` is named now: the last of the renames `names` chains from it. A rename always
/// names a fresh id, so a chain is no longer than `names`.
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

/// Every string of `value` that `names` renames, replaced by what it is named now: an id is a
/// string no other value spells.
pub(crate) fn rename(value: &mut Value, names: &FxHashMap<String, String>) {
    match value {
        Value::String(text) => {
            let current = resolve(names, text);
            if current != text.as_str() {
                *text = current.to_owned();
            }
        }
        Value::Array(items) => {
            for item in items {
                rename(item, names);
            }
        }
        Value::Object(fields) => {
            for field in fields.values_mut() {
                rename(field, names);
            }
        }
        _ => {}
    }
}

/// The four files of a probe's outbox named after `name`, held in `memory`, each wrapped by `wrap`.
#[cfg(feature = "bench")]
fn probed(
    memory: &lsm::MemoryIo,
    name: &str,
    wrap: &dyn Fn(Arc<dyn lsm::File>) -> Arc<dyn lsm::File>,
) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
    let [first, second, kept, other] = names(name);
    Ok([
        wrap(lsm::Io::open(memory, &first).map_err(io)?),
        wrap(lsm::Io::open(memory, &second).map_err(io)?),
        wrap(lsm::Io::open(memory, &kept).map_err(io)?),
        wrap(lsm::Io::open(memory, &other).map_err(io)?),
    ])
}

/// The key every probe's outbox is sealed under, each open with its own salt.
#[cfg(feature = "bench")]
pub(crate) fn keyed() -> Arc<Cipher> {
    Arc::new(Cipher::beside(&lsm::bench_key()))
}

/// The torn-tail probe (docs/spec/storage/outbox.md, Cut): calls `a` and `b` and then `stale`
/// more are appended, unsynced; a power cut keeps the stale ones and loses `b`, its bytes zeros;
/// an open appends `d`, exactly as long as `b`, over `b`'s place; a second open reads the file.
/// Answers how many of the stale calls that second open reads as live: each one a call the cut
/// lost the frame before, read again after a later write.
#[cfg(feature = "bench")]
pub fn torn(stale: usize) -> Result<usize, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "torn", &|file| file);
    let call = |id: String| Frame::Call {
        id,
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: "{}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("a".to_owned())])?;
    let lost = outbox.end;
    outbox.probe(&[call("b".to_owned())])?;
    let after = outbox.end;
    for at in 0..stale {
        outbox.probe(&[call(format!("stale{at}"))])?;
    }
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let zeros = vec![0; usize::try_from(after - lost).unwrap_or(0)];
    file.write(lost, &zeros).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("d".to_owned())])?;
    if outbox.end != after {
        return Err(unreadable(
            "the probe's later call is not as long as the one lost",
        ));
    }
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok(outbox
        .calls()?
        .iter()
        .filter(|(id, _)| id.starts_with("stale"))
        .count())
}

/// A file on a full disk once `full` is set: a write within what it holds lands, one growing it
/// lands all but its last byte and fails, as a short write does.
#[cfg(feature = "bench")]
struct Full {
    file: Arc<dyn lsm::File>,
    full: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(feature = "bench")]
impl lsm::File for Full {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.full.load(std::sync::atomic::Ordering::Acquire)
            && at + bytes.len() as u64 > self.file.size()?
        {
            if let Some((_, landed)) = bytes.split_last() {
                self.file.write(at, landed)?;
            }
            return Err(lsm::Error::Io {
                file: "outbox".to_owned(),
                detail: "no space left on device".to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// The full-disk probe (docs/spec/storage/outbox.md, Invariant): writes churn until a compaction
/// is near, the disk fills, and writes go on until `tries` appends answered failure, as the store
/// answers their commits `EMBEDDED_STORAGE`, or with `grow` two calls a write until one fails at
/// its own write. Answers the appends that landed on the full disk and the failed calls a reopen
/// reads live.
#[cfg(feature = "bench")]
pub fn refused(tries: usize, grow: bool) -> Result<(usize, usize), StorageError> {
    let memory = lsm::MemoryIo::new();
    let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let files = || {
        probed(&memory, "refused", &|file| {
            Arc::new(Full {
                file,
                full: Arc::clone(&full),
            })
        })
    };
    let call = |id: String| Frame::Call {
        id,
        identity: "probe".to_owned(),
        path: "notes:editTitle".to_owned(),
        args: "{\"title\":\"a title being typed\"}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut previous: Option<String> = None;
    let mut at = 0;
    while !grow && outbox.index.dead + 4096 < outbox.index.live.max(RESERVE as u64) {
        let id = format!("churn{at:08}");
        let mut frames = vec![call(id.clone())];
        frames.extend(previous.replace(id).map(|id| Frame::Settled(vec![id])));
        outbox.probe(&frames)?;
        outbox.reserve()?;
        at += 1;
    }
    if grow {
        outbox.probe(&[call("seed".to_owned())])?;
    }
    full.store(true, std::sync::atomic::Ordering::Release);
    let filled = at;
    let mut failed = Vec::new();
    while failed.len() < tries {
        if at > 1_000_000 {
            return Err(unreadable("the probe's full disk never failed an append"));
        }
        let id = format!("churn{at:08}");
        let mut frames = vec![call(id.clone())];
        if grow {
            frames.push(call(format!("{id}b")));
        } else {
            frames.extend(previous.take().map(|id| Frame::Settled(vec![id])));
        }
        match outbox.probe(&frames) {
            Ok(_) => previous = Some(id),
            Err(_) => failed.push(id),
        }
        at += 1;
    }
    let landed = at - filled - failed.len();
    drop(outbox);
    full.store(false, std::sync::atomic::Ordering::Release);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let live = failed
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count();
    Ok((landed, live))
}

#[cfg(feature = "bench")]
fn counted(
    memory: &lsm::MemoryIo,
    name: &str,
    counts: &'static lsm::counted::Counts,
) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
    probed(memory, name, &|file| {
        lsm::counted::Counted::file(file, lsm::counted::Class::Outbox, counts)
    })
}

/// What the growth probe counted: the writes that grew the current file, the truncates and the
/// times a file was asked its size; and the frame bytes the round trips appended and the
/// compactions they ran.
#[cfg(feature = "bench")]
pub struct Grown {
    pub extends: u64,
    pub truncates: u64,
    pub sizes: u64,
    pub appended: u64,
    pub compactions: u64,
}

/// The growth probe: `n` round trips of a replicated write, each a call and then its `settled`,
/// with a host's step after each writing the zeros it calls for.
#[cfg(feature = "bench")]
pub fn grown(n: usize) -> Result<Grown, StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "grown", counts)?, keyed())?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    let (mut appended, mut compactions) = (0, 0);
    let mut append = |outbox: &mut Outbox, frames: &[Frame]| -> Result<(), StorageError> {
        let (epoch, end) = (outbox.epoch, outbox.end.max(FRAMES as u64));
        outbox.probe(frames)?;
        let bytes = if outbox.epoch == epoch {
            outbox.end - end
        } else {
            let header = Header::read(outbox.files[outbox.current].as_ref(), &outbox.cipher)?
                .header()
                .ok_or_else(|| unreadable("a compaction left no header"))?;
            compactions += u64::from(epoch > 0);
            outbox.end - FRAMES as u64 - header.region
        };
        appended += bytes;
        outbox.reserve()?;
        Ok(())
    };
    for at in 0..n {
        let id = format!("call{at:08}");
        append(
            &mut outbox,
            &[Frame::Call {
                id: id.clone(),
                identity: "probe".to_owned(),
                path: "notes:editTitle".to_owned(),
                args: format!("{{\"id\":\"{id}\",\"title\":\"a title being typed\"}}"),
                inserts: Vec::new(),
                images: Vec::new(),
                receipt: None,
            }],
        )?;
        append(&mut outbox, &[Frame::Settled(vec![id])])?;
    }
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok(Grown {
        extends: tally.extends,
        truncates: tally.truncates,
        sizes: tally.sizes,
        appended,
        compactions,
    })
}

#[cfg(feature = "bench")]
type Opening<'a> = &'a mut dyn FnMut() -> Result<(), StorageError>;

#[cfg(feature = "bench")]
pub fn reopened(
    size: usize,
    calls: usize,
    measure: &mut dyn FnMut(Opening<'_>) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "reopened", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let args = format!("{{\"body\":\"{}\"}}", "x".repeat(size));
    for at in 0..calls {
        outbox.probe(&[Frame::Call {
            id: format!("call{at:08}"),
            identity: "probe".to_owned(),
            path: "notes:put".to_owned(),
            args: args.clone(),
            inserts: Vec::new(),
            images: Vec::new(),
            receipt: None,
        }])?;
    }
    drop(outbox);
    measure(&mut || Outbox::open(files()?, keyed()).map(drop))
}

#[cfg(feature = "bench")]
pub fn rebound(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "rebound", counts)?, keyed())?;
    let mut fields = Object::new();
    fields.insert("ref", Value::String("minted".to_owned()));
    fields.insert("body", Value::String("x".repeat(1024)));
    let rows: Vec<(String, Object)> = (0..256)
        .map(|at| (format!("row{at:04}"), fields.clone()))
        .collect();
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &rows)?;
    outbox.keep_end()?;
    outbox.sync()?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    for at in 0..n {
        let id = format!("call{at:08}");
        outbox.probe(&[Frame::Call {
            id: id.clone(),
            identity: "probe".to_owned(),
            path: "notes:editTitle".to_owned(),
            args: format!("{{\"id\":\"{id}\",\"title\":\"a title being typed\"}}"),
            inserts: Vec::new(),
            images: Vec::new(),
            receipt: None,
        }])?;
        outbox.reserve()?;
        outbox.probe(&[
            Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![(format!("minted{at:08}"), format!("hosted{at:08}"))],
            },
            Frame::Settled(vec![id]),
        ])?;
        outbox.reserve()?;
        outbox.sync()?;
    }
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok((outbox.filled[0] + outbox.filled[1], tally.bytes))
}

#[cfg(feature = "bench")]
pub fn unemptied(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "unemptied", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut fields = Object::new();
    fields.insert("body", Value::String("x".repeat(256 * 1024 / n)));
    let rows: Vec<(String, Object)> = (0..n)
        .map(|at| (format!("row{at:04}"), fields.clone()))
        .collect();
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &rows)?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    restored.pop();
    outbox.shelve("probe", &restored);
    outbox.probe(&[])?;
    outbox.order()?;
    let left = 1 - outbox.kept_now().file;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.sync()?;
    outbox.shelves[left].size().map_err(io)
}

#[cfg(feature = "bench")]
fn drafts(count: usize, each: usize, named: &str) -> Vec<(String, Object)> {
    let mut fields = Object::new();
    fields.insert("ref", Value::String(named.to_owned()));
    fields.insert("body", Value::String("x".repeat(each)));
    (0..count)
        .map(|at| (format!("row{at:06}"), fields.clone()))
        .collect()
}

#[cfg(feature = "bench")]
fn readable(outbox: &Outbox) -> (u64, u64, u64) {
    let (mut read, mut named) = (0, 0);
    let Some(mut items) = outbox.items("probe") else {
        return (0, 0, 0);
    };
    while let Ok(Some(keep)) = items.next() {
        read += 1;
        if let Keep::Row { mut value, .. } = keep {
            outbox.rename(&mut value);
            if let Value::Object(fields) = &value {
                named += u64::from(fields.get("ref") == Some(&Value::String("hosted".to_owned())));
            }
        }
    }
    (read, named, items.damaged() as u64)
}

#[cfg(feature = "bench")]
fn churned(outbox: &mut Outbox, at: &mut usize, refused: &mut u64) {
    let id = format!("churn{at:08}");
    *at += 1;
    let call = Frame::Call {
        id: id.clone(),
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: format!("{{\"body\":\"{}\"}}", "y".repeat(16 * 1024)),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    };
    *refused += u64::from(outbox.probe(&[call]).is_err());
    *refused += u64::from(outbox.probe(&[Frame::Settled(vec![id])]).is_err());
}

/// docs/spec/storage/outbox.md, Compact
#[cfg(feature = "bench")]
pub fn moved(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "moved", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut durable = Vec::new();
    for file in &outbox.files {
        let mut bytes = vec![0; usize::try_from(file.size().map_err(io)?).unwrap_or(0)];
        file.read(0, &mut bytes).map_err(io)?;
        durable.push(bytes);
    }
    for _ in 0..2 {
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let (mut restored, mut index) = (Vec::new(), 0);
        while items.next()?.is_some() {
            index += 1;
            if index % 2 == 0 {
                restored.push(items.done()?);
            }
        }
        outbox.shelve("probe", &restored);
        outbox.probe(&[])?;
    }
    for (file, bytes) in outbox.files.iter().zip(&durable) {
        file.truncate(0).map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(n as u64 - readable(&outbox).0)
}

/// docs/spec/storage/outbox.md, Kept
#[cfg(feature = "bench")]
pub fn unkept_moved(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "unmoved", &|file| file)?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(256, 4096, "minted"))?;
    outbox.unkeep();
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(1, 64, "minted"))?;
    outbox.keep_end()?;
    if outbox.unkeep() {
        outbox.probe(&[])?;
    }
    outbox.sync()?;
    Ok((n as u64).saturating_sub(readable(&outbox).0))
}

#[cfg(feature = "bench")]
pub struct Rotted {
    pub refused: u64,
    pub read: u64,
    pub renamed: u64,
    pub damaged: u64,
}

/// docs/spec/storage/outbox.md, Damaged
#[cfg(feature = "bench")]
pub fn rotted(n: usize, length: bool) -> Result<Rotted, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rotted", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    let bad = if length { at } else { at + HEAD as u64 + 8 };
    let mut byte = [0; 1];
    file.read(bad, &mut byte).map_err(io)?;
    byte[0] ^= 0x40;
    file.write(bad, &byte).map_err(io)?;
    let (mut round, mut refused) = (0, 0);
    refused += u64::from(
        outbox
            .probe(&[Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![("minted".to_owned(), "hosted".to_owned())],
            }])
            .is_err(),
    );
    for _ in 0..64 {
        churned(&mut outbox, &mut round, &mut refused);
    }
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    let (read, renamed, damaged) = readable(&outbox);
    Ok(Rotted {
        refused,
        read,
        renamed,
        damaged,
    })
}

/// docs/spec/storage/outbox.md, Renames
#[cfg(feature = "bench")]
pub fn rebased(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rebased", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let call = |id: String, row: String, side: &str, version: f64| {
        let mut fields = Object::new();
        fields.insert("side", Value::String(side.to_owned()));
        fields.insert("version", Value::Float64(version));
        Frame::Call {
            id,
            identity: "probe".to_owned(),
            path: "probe:write".to_owned(),
            args: "{}".to_owned(),
            inserts: Vec::new(),
            images: vec![Image::Value {
                table: "notes".to_owned(),
                row_id: row,
                value: Value::Object(fields),
                collaborative: Vec::new(),
                creation_time: 1.0,
            }],
            receipt: None,
        }
    };
    let mut pairs = Vec::with_capacity(n);
    for at in 0..n {
        let (device, hosted) = (format!("d{at:06}"), format!("h{at:06}"));
        outbox.probe(&[
            call(format!("first{at}"), device.clone(), "device", 1.0),
            call(format!("second{at}"), hosted.clone(), "hosted", 2.0),
            call(format!("third{at}"), device.clone(), "device", 3.0),
        ])?;
        pairs.push((device, hosted));
    }
    outbox.probe(&[Frame::Bound {
        identity: "probe".to_owned(),
        pairs,
    }])?;
    let (mut round, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut round, &mut refused);
    }
    churned(&mut outbox, &mut round, &mut refused);
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut wrong = 0;
    for at in 0..n {
        let carried = outbox
            .read(&format!("third{at}"))?
            .ok_or_else(|| unreadable("the probe's call is gone"))?;
        let held = carried.images.iter().any(|image| match image {
            Image::Value {
                value: Value::Object(fields),
                ..
            } => fields.get("side") == Some(&Value::String("device".to_owned())),
            _ => false,
        });
        wrong += u64::from(!held);
    }
    Ok(wrong)
}

/// docs/spec/storage/outbox.md, Append
#[cfg(feature = "bench")]
pub fn appended(
    size: usize,
    calls: usize,
    measure: &mut dyn FnMut(Appends<'_>) -> Result<(), StorageError>,
) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "appended", counts)?, keyed())?;
    outbox.probe(&[Frame::Settled(Vec::new())])?;
    let args = format!("{{\"body\":\"{}\"}}", "x".repeat(size));
    let frames: Vec<Frame> = (0..calls)
        .map(|at| Frame::Call {
            id: format!("call{at:08}"),
            identity: "probe".to_owned(),
            path: "notes:put".to_owned(),
            args: args.clone(),
            inserts: Vec::new(),
            images: Vec::new(),
            receipt: None,
        })
        .collect();
    let reach = (calls as u64 + 2) * (size as u64 + 1024) + RESERVE as u64;
    outbox.files[outbox.current]
        .write(outbox.held + reach, &[0])
        .map_err(io)?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    measure(&mut || {
        for frame in &frames {
            outbox.probe(std::slice::from_ref(frame))?;
        }
        Ok(())
    })?;
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok((tally.writes, tally.bytes))
}

/// docs/spec/storage/outbox.md, Compact
#[cfg(feature = "bench")]
pub fn compacted(
    size: usize,
    bound: bool,
    measure: &mut dyn FnMut(Appends<'_>) -> Result<(), StorageError>,
) -> Result<(), StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "compacted", &|file| file)?, keyed())?;
    outbox.probe(&[Frame::Call {
        id: "long".to_owned(),
        identity: "probe".to_owned(),
        path: "notes:put".to_owned(),
        args: format!("{{\"body\":\"{}\"}}", "x".repeat(size)),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    }])?;
    if bound {
        outbox.probe(&[Frame::Bound {
            identity: "probe".to_owned(),
            pairs: vec![("minted".to_owned(), "hosted".to_owned())],
        }])?;
    }
    outbox.sync()?;
    outbox.look()?;
    outbox.index.dead = outbox.index.live.max(RESERVE as u64);
    measure(&mut || outbox.tidy())
}

/// The typing probe's keystrokes, which its caller measures.
#[cfg(feature = "bench")]
pub type Appends<'a> = &'a mut dyn FnMut() -> Result<(), StorageError>;

/// What the typing probe's keystrokes cost the outbox, over all of them.
#[cfg(feature = "bench")]
pub struct Typed {
    pub fetched: u64,
    pub written: u64,
}

/// The typing probe: a row whose `body` is `size` bytes, written once as a call's image, then
/// `keystrokes` calls each writing it again with one character more in its body, or in its
/// title when `title`. `measure` runs the keystrokes' appends, every frame built before it and
/// the memory file's pages allocated before it.
/// Answers the bytes the appends read back and wrote.
#[cfg(feature = "bench")]
pub fn typed(
    size: usize,
    keystrokes: usize,
    title: bool,
    measure: &mut dyn FnMut(Appends<'_>) -> Result<(), StorageError>,
) -> Result<Typed, StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "typed", counts)?, keyed())?;
    let mut heading = String::from("a title");
    let mut body = "x".repeat(size);
    let call = |at: usize, heading: &str, body: &str| {
        let mut row = Object::new();
        row.insert("title", Value::String(heading.to_owned()));
        row.insert("body", Value::String(body.to_owned()));
        Frame::Call {
            id: format!("call{at:08}"),
            identity: "probe".to_owned(),
            path: "notes:save".to_owned(),
            args: "{}".to_owned(),
            inserts: Vec::new(),
            images: vec![Image::Value {
                table: "notes".to_owned(),
                row_id: "k0".to_owned(),
                value: Value::Object(row),
                collaborative: Vec::new(),
                creation_time: 1.0,
            }],
            receipt: None,
        }
    };
    outbox.probe(&[call(0, &heading, &body)])?;
    let frames: Vec<Frame> = (1..=keystrokes)
        .map(|at| {
            if title {
                heading.push('a');
            } else {
                body.push('a');
            }
            call(at, &heading, &body)
        })
        .collect();
    // The memory file's pages, reached before the measure, so it counts the appends alone and
    // not the pages a file on disk never allocates.
    let reach = (keystrokes as u64 + 2) * (size as u64 + 1024) + RESERVE as u64;
    outbox.files[outbox.current]
        .write(outbox.held + reach, &[0])
        .map_err(io)?;
    let before = counts.read()[lsm::counted::Class::Outbox as usize];
    measure(&mut || {
        for frame in &frames {
            outbox.probe(std::slice::from_ref(frame))?;
        }
        Ok(())
    })?;
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok(Typed {
        fetched: tally.fetched,
        written: tally.bytes,
    })
}

#[cfg(feature = "bench")]
struct Armed {
    file: Arc<dyn lsm::File>,
    index: usize,
    bits: Arc<std::sync::atomic::AtomicU8>,
}

#[cfg(feature = "bench")]
impl Armed {
    const fn failure() -> &'static str {
        "the probe's failure"
    }
}

#[cfg(feature = "bench")]
impl lsm::File for Armed {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        let bit = 1 << self.index;
        if self
            .bits
            .fetch_and(!bit, std::sync::atomic::Ordering::AcqRel)
            & bit
            != 0
        {
            return Err(lsm::Error::Io {
                file: "outbox".to_owned(),
                detail: Self::failure().to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

#[cfg(feature = "bench")]
type Arming = Arc<std::sync::atomic::AtomicU8>;

#[cfg(feature = "bench")]
fn armed(memory: &lsm::MemoryIo, name: &str) -> Result<(Outbox, Arming), StorageError> {
    let armed = Arc::new(std::sync::atomic::AtomicU8::new(0));
    let index = std::sync::atomic::AtomicUsize::new(0);
    let outbox = Outbox::open(
        probed(memory, name, &|file| {
            Arc::new(Armed {
                file,
                index: index.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                bits: Arc::clone(&armed),
            })
        })?,
        keyed(),
    )?;
    Ok((outbox, armed))
}

#[cfg(feature = "bench")]
fn images(outbox: &Outbox) -> Result<Vec<Vec<u8>>, StorageError> {
    outbox
        .files
        .iter()
        .map(|file| {
            let mut bytes = vec![0; usize::try_from(file.size().map_err(io)?).unwrap_or(0)];
            file.read(0, &mut bytes).map_err(io)?;
            Ok(bytes)
        })
        .collect()
}

#[cfg(feature = "bench")]
fn power_cut(outbox: &Outbox, images: &[Vec<u8>]) -> Result<(), StorageError> {
    for (file, bytes) in outbox.files.iter().zip(images) {
        file.truncate(0).map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    Ok(())
}

#[cfg(feature = "bench")]
fn bound_to(identity: &str, from: &str, to: &str) -> Frame {
    Frame::Bound {
        identity: identity.to_owned(),
        pairs: vec![(from.to_owned(), to.to_owned())],
    }
}

#[cfg(feature = "bench")]
pub struct Unlaid {
    pub moved: u64,
    pub left: u64,
    pub cut: u64,
    pub retried: u64,
}

#[cfg(feature = "bench")]
pub fn unlaid(n: usize) -> Result<Unlaid, StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, arming) = armed(&memory, "unlaid")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    let from = outbox.index.kept.file;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    arming.store(
        1 << (1 - outbox.current),
        std::sync::atomic::Ordering::Release,
    );
    let failed = outbox
        .probe(&[Frame::Settled(vec!["none".to_owned()])])
        .is_err();
    arming.store(0, std::sync::atomic::Ordering::Release);
    let moved = u64::from(outbox.shelves[1 - from].size().map_err(io)? > 0);
    if !failed {
        return Err(unreadable("the probe's lay did not fail"));
    }
    outbox.sync()?;
    let left = outbox.shelves[1 - from].size().map_err(io)?;
    let survivor = images(&outbox)?;
    power_cut(&outbox, &durable)?;
    let cut = Outbox::open(probed(&memory, "unlaid", &|file| file)?, keyed())?;
    let cut_read = readable(&cut).0;
    drop(cut);
    power_cut(&outbox, &survivor)?;
    outbox.probe(&[Frame::Settled(vec!["none".to_owned()])])?;
    outbox.sync()?;
    Ok(Unlaid {
        moved,
        left,
        cut: (n as u64).saturating_sub(cut_read),
        retried: (n as u64).saturating_sub(readable(&outbox).0),
    })
}

#[cfg(feature = "bench")]
pub fn withdrawn_pinned(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, arming) = armed(&memory, "pinned")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    let shelve = |outbox: &mut Outbox, skip: usize| -> Result<(), StorageError> {
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let (mut restored, mut index) = (Vec::new(), 0);
        while items.next()?.is_some() {
            index += 1;
            if index > skip {
                restored.push(items.done()?);
            }
        }
        outbox.shelve("probe", &restored);
        Ok(())
    };
    let cut_read = |outbox: &Outbox| -> Result<u64, StorageError> {
        let held = images(outbox)?;
        power_cut(outbox, &durable)?;
        let cut = Outbox::open(probed(&memory, "pinned", &|file| file)?, keyed())?;
        let read = readable(&cut).0;
        drop(cut);
        power_cut(outbox, &held)?;
        Ok((n as u64).saturating_sub(read))
    };
    shelve(&mut outbox, (n / 2).max(1))?;
    arming.store(1 << outbox.current, std::sync::atomic::Ordering::Release);
    if outbox.probe(&[]).is_ok() {
        return Err(unreadable("the probe's append did not fail"));
    }
    arming.store(0, std::sync::atomic::Ordering::Release);
    let withdrawn = cut_read(&outbox)?;
    outbox.probe(&[])?;
    shelve(&mut outbox, 1)?;
    outbox.probe(&[])?;
    Ok((withdrawn, cut_read(&outbox)?))
}

#[cfg(feature = "bench")]
pub struct Extents {
    pub overlap: u64,
    pub unnamed: u64,
    pub unread: u64,
    pub abandoned: u64,
}

#[cfg(feature = "bench")]
fn kept_chunks(
    outbox: &mut Outbox,
    id: &str,
    chunks: usize,
    size: usize,
) -> Result<(), StorageError> {
    let mut left = chunks;
    let filed = Filed {
        id,
        content_type: None,
        source: None,
        created: 0,
        size: (chunks * size) as u64,
    };
    outbox.keep_file("probe", &filed, &mut |into| {
        if left == 0 {
            return Ok(false);
        }
        left -= 1;
        into.resize(into.len() + size, 7);
        Ok(true)
    })
}

#[cfg(feature = "bench")]
fn flip(file: &dyn lsm::File, at: u64, mask: u8) -> Result<(), StorageError> {
    let mut byte = [0; 1];
    file.read(at, &mut byte).map_err(io)?;
    byte[0] ^= mask;
    file.write(at, &byte).map_err(io)
}

#[cfg(feature = "bench")]
pub fn extents(n: usize) -> Result<Extents, StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "extents")?;
    let row = 1024;
    let at_of = |outbox: &Outbox| outbox.filled[outbox.index.kept.file];
    outbox.keep_begin()?;
    let good = at_of(&outbox);
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    let rotted_file = at_of(&outbox);
    kept_chunks(&mut outbox, "rotted-file", 3, 4096)?;
    let cut_row = at_of(&outbox);
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(n, row, "minted"))?;
    let cut_file = at_of(&outbox);
    kept_chunks(&mut outbox, "cut-file", 3, 4096)?;
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_rows("probe", "drafts", &drafts(n, row, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let shelf = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let frame_end = |at: u64| -> Result<u64, StorageError> {
        let mut head = [0; 4];
        shelf.read(at, &mut head).map_err(io)?;
        Ok(at + AROUND as u64 + u64::from(u32::from_be_bytes(head)))
    };
    let mut second = good;
    for _ in 0..n / 2 {
        second = frame_end(second)?;
    }
    flip(shelf.as_ref(), second + HEAD as u64 + 8, 0x40)?;
    let chunk = frame_end(rotted_file)?;
    flip(shelf.as_ref(), chunk + HEAD as u64 + 8, 0x40)?;
    flip(shelf.as_ref(), cut_row, 0x40)?;
    let chunk = frame_end(frame_end(cut_file)?)?;
    flip(shelf.as_ref(), chunk, 0x40)?;
    let damaged_bytes = |outbox: &Outbox| -> Result<u64, StorageError> {
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe's index named nothing"))?;
        while items.next()?.is_some() {}
        Ok(items.damaged.iter().map(|&(_, length)| length).sum())
    };
    let before = damaged_bytes(&outbox)?;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.probe(&[Frame::Settled(vec!["none".to_owned()])])?;
    outbox.sync()?;
    let overlaps = |outbox: &Outbox| -> u64 {
        let mut runs: Vec<(u64, u64)> = outbox
            .index
            .kept
            .runs
            .iter()
            .map(|run| (run.at, run.at + run.length))
            .collect();
        runs.sort_unstable();
        runs.array_windows().filter(|[a, b]| a.1 > b.0).count() as u64
    };
    let mut overlap = overlaps(&outbox);
    let unnamed = before.saturating_sub(damaged_bytes(&outbox)?);
    let unread = (2 * n as u64 + 1).saturating_sub(readable(&outbox).0);
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe's rewrite named nothing"))?;
    let mut taken = Vec::new();
    let mut failures = 0;
    while let Some(keep) = items.next()? {
        if matches!(keep, Keep::File { .. }) {
            while let Ok(Some(_)) = items.chunk() {}
            items.abandon()?;
            failures += 1;
        } else {
            taken.push(items.done()?);
        }
    }
    drop(items);
    outbox.shelve("probe", &taken);
    outbox.probe(&[])?;
    outbox.sync()?;
    overlap += overlaps(&outbox);
    let mut rest = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe's restore named nothing"))?;
    let mut files = 0;
    while let Some(keep) = rest.next()? {
        files += u64::from(matches!(keep, Keep::File { .. }));
    }
    let left: u64 = rest.damaged.iter().map(|&(_, length)| length).sum();
    Ok(Extents {
        overlap,
        unnamed: unnamed + before.saturating_sub(left),
        unread,
        abandoned: failures - files.min(failures),
    })
}

#[cfg(feature = "bench")]
pub fn rewritten(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let wrong = |outbox: &Outbox,
                 newest: &dyn Fn(usize) -> &'static str|
     -> Result<u64, StorageError> {
        let latest = outbox.latest("probe")?;
        let mut items = outbox
            .items("probe")
            .ok_or_else(|| unreadable("the probe kept nothing"))?;
        let mut wrong = 0;
        while let Some(keep) = items.next()? {
            let Keep::Row { table, id, value } = keep else {
                continue;
            };
            let at = items.done()?.0;
            if latest.get(&(table, id.clone())) != Some(&at) {
                continue;
            }
            let row: usize = id
                .strip_prefix("row")
                .and_then(|at| at.parse().ok())
                .unwrap_or(usize::MAX);
            let Value::Object(fields) = &value else {
                continue;
            };
            wrong += u64::from(fields.get("ref") != Some(&Value::String(newest(row).to_owned())));
        }
        Ok(wrong)
    };
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "rewritten")?;
    let each = (1 << 20) / n;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, each, "one"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, each, "two"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let copies = 2 * n as u64;
    outbox.probe(&[bound_to("probe", "unrelated", "renamed")])?;
    let (mut at, mut refused) = (0, 0);
    while !outbox.due() {
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.probe(&[Frame::Settled(vec!["none".to_owned()])])?;
    outbox.sync()?;
    let rewrite = wrong(&outbox, &|_| "two")?;
    let unread = copies.saturating_sub(readable(&outbox).0);
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n / 2, each, "three"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let latest = outbox.latest("probe")?;
    let mut older = Vec::new();
    while let Some(keep) = items.next()? {
        if let Keep::Row { table, id, .. } = keep {
            let extent = items.done()?;
            if latest.get(&(table, id)) != Some(&extent.0) {
                older.push(extent);
            }
        }
    }
    let half = n / 2;
    outbox.shelve("probe", &older);
    outbox.probe(&[])?;
    outbox.sync()?;
    let moved = wrong(&outbox, &|row| if row < half { "three" } else { "two" })?;
    Ok((rewrite, moved, unread))
}

#[cfg(feature = "bench")]
pub fn resynced(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, _) = armed(&memory, "resynced")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let shelf = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        shelf.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    flip(shelf.as_ref(), at, 0x40)?;
    let (reached, _, _) = readable(&outbox);
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    while items.next()?.is_some() {}
    let mut found = 0;
    let mut scanned = 0;
    for &(from, length) in &items.damaged {
        let mut bytes = vec![0; usize::try_from(length).unwrap_or(0)];
        shelf.read(from, &mut bytes).map_err(io)?;
        scanned += length;
        let sealing = outbox.sealing(Place::Kept(Outbox::kept(outbox.index.kept.file)));
        let mut cursor = 0;
        while cursor + AROUND < bytes.len() {
            let size = u32::from_be_bytes([
                bytes[cursor],
                bytes[cursor + 1],
                bytes[cursor + 2],
                bytes[cursor + 3],
            ]) as usize;
            let payload = cursor + HEAD;
            let holds = size > 0 && payload + size + TAG <= bytes.len() && {
                let mut nonce = [0; NONCE];
                nonce.copy_from_slice(&bytes[cursor + 4..payload]);
                let mut opened = bytes[payload..payload + size].to_vec();
                sealing.cipher.open(
                    &sealing.data(from + cursor as u64),
                    &nonce,
                    &mut opened,
                    &bytes[payload + size..payload + size + TAG],
                ) && Keep::decode(&opened, "probe", true).is_ok()
            };
            if holds {
                found += 1;
                cursor = payload + size + TAG;
            } else {
                cursor += 1;
            }
        }
    }
    Ok((reached, found, scanned))
}

/// docs/spec/storage/outbox.md, Renames and Damaged: M4 of review-wsealoutbox3. `n` kept rows
/// naming a device id a rename binds, every read of the kept file failing through 256 round trips,
/// then reading again. Answers the appends refused, the kept rows unread, and those a reopen does
/// not read through the rename.
#[cfg(feature = "bench")]
pub fn unread_page(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unread", &|file| file)?;
    let unread = Unread::new(&all[2], 0, u64::MAX);
    let mut outbox = Outbox::open(unread.files(&all), keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    unread.fail(true);
    let (mut at, mut refused) = (0, 0);
    for _ in 0..256 {
        churned(&mut outbox, &mut at, &mut refused);
    }
    unread.fail(false);
    outbox.sync()?;
    let read = readable(&outbox).0;
    drop(outbox);
    let outbox = Outbox::open(unread.files(&all), keyed())?;
    let size = n as u64;
    Ok((
        refused,
        size.saturating_sub(read),
        size.saturating_sub(readable(&outbox).1),
    ))
}

#[cfg(feature = "bench")]
const MARK: &str = "plainmarkxyzzy";

/// A call that writes row `at` of `drafts`, its arguments and its row's value naming [`MARK`].
#[cfg(feature = "bench")]
fn marked(at: usize) -> Frame {
    let mut value = Object::new();
    value.insert("secret", Value::String(format!("{MARK}{at}")));
    Frame::Call {
        id: format!("call{at:06}"),
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: format!("{{\"secret\":\"{MARK}{at}\"}}"),
        inserts: Vec::new(),
        images: vec![Image::Value {
            table: "drafts".to_owned(),
            row_id: format!("row{at:06}"),
            value: Value::Object(value),
            collaborative: Vec::new(),
            creation_time: 1.0,
        }],
        receipt: None,
    }
}

/// How many times [`MARK`] lies in `files`, as their bytes stand.
#[cfg(feature = "bench")]
fn plain(files: &[&Arc<dyn lsm::File>]) -> Result<u64, StorageError> {
    let mut found = 0;
    for file in files {
        let size = usize::try_from(file.size().map_err(io)?).unwrap_or(0);
        let mut bytes = vec![0; size];
        file.read(0, &mut bytes).map_err(io)?;
        found += bytes
            .windows(MARK.len())
            .filter(|window| *window == MARK.as_bytes())
            .count() as u64;
    }
    Ok(found)
}

/// The calls of `outbox` read back whole, each naming [`MARK`] in its arguments and its image.
#[cfg(feature = "bench")]
fn replayed(outbox: &mut Outbox) -> Result<u64, StorageError> {
    let mut read = 0;
    for id in outbox.ids("probe")? {
        let Some(carried) = outbox.read(&id)? else {
            continue;
        };
        let named = |value: &Value| {
            matches!(value, Value::Object(fields)
                if matches!(fields.get("secret"), Some(Value::String(text)) if text.starts_with(MARK)))
        };
        let image =
            matches!(carried.images.as_slice(), [Image::Value { value, .. }] if named(value));
        read += u64::from(named(&carried.args) && image);
    }
    Ok(read)
}

/// docs/spec/storage/outbox.md, Key, Frame: an outbox of `n` calls, each writing its own row,
/// and `n` kept rows, every one naming [`MARK`].
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Sealed {
    /// Times [`MARK`] lies in the four files once written and synced.
    pub plain: u64,
    /// The bytes and frames the calls' appends wrote (each a base and a call).
    pub bytes: u64,
    pub frames: u64,
    /// The bytes the kept rows' frames span.
    pub kept: u64,
    /// AEAD messages the appends sealed, and a reopen and a read of every call opened.
    pub seals: u64,
    pub opens: u64,
    /// Calls and kept rows a reopen read back whole.
    pub calls: u64,
    pub rows: u64,
    /// Calls an open under another key reads, then a reopen under the store's own.
    pub foreign: u64,
    pub owned: u64,
    /// Calls a reopen reads with one byte of call `n / 2`'s base flipped, and with both header
    /// copies' tags flipped.
    pub torn: u64,
    pub headless: u64,
}

/// docs/spec/storage/outbox.md, Key, Frame
#[cfg(feature = "bench")]
pub fn sealed(n: usize) -> Result<Sealed, StorageError> {
    use lsm::counted::AEAD;
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "sealed", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut report = Sealed::default();
    outbox.probe(&[])?;
    let (before, _) = AEAD.read();
    let mut middle = 0;
    for at in 0..n {
        let from = outbox.end.max(FRAMES as u64);
        if at == n / 2 {
            middle = from;
        }
        outbox.probe(&[marked(at)])?;
        report.bytes += outbox.end - from;
    }
    report.frames = 2 * n as u64;
    report.seals = AEAD.read().0 - before;
    outbox.keep_begin()?;
    let from = outbox.filled[outbox.index.kept.file];
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, MARK))?;
    report.kept = outbox.filled[outbox.index.kept.file] - from;
    outbox.keep_end()?;
    outbox.sync()?;
    let [first, second] = &outbox.files;
    let [kept, other] = &outbox.shelves;
    report.plain = plain(&[first, second, kept, other])?;
    let calls = Arc::clone(first);
    drop(outbox);
    let (_, before) = AEAD.read();
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.calls = replayed(&mut outbox)?;
    report.opens = AEAD.read().1 - before;
    report.rows = readable(&outbox).0;
    drop(outbox);
    let other = Arc::new(Cipher::beside(&lsm::Key::new([9; 32], [1; 32])));
    let mut outbox = Outbox::open(files()?, other)?;
    report.foreign = replayed(&mut outbox)? + readable(&outbox).0;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.owned = replayed(&mut outbox)?;
    drop(outbox);
    flip(calls.as_ref(), middle + HEAD as u64 + 2, 0x40)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.torn = replayed(&mut outbox)?;
    drop(outbox);
    for copy in [0, COPY as u64] {
        flip(calls.as_ref(), copy + (SEALED_HEADER - 1) as u64, 0x40)?;
    }
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.headless = replayed(&mut outbox)?;
    Ok(report)
}

/// A frame of format 7: its payload's length, its checksum, then the payload.
#[cfg(feature = "bench")]
fn summed(payload: &[u8], out: &mut Vec<u8>) -> Result<(), StorageError> {
    let length = u32::try_from(payload.len()).map_err(|_| oversized())?;
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&checksum(payload).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// A file of calls of format 7 at `epoch` holding no region: both header copies, zeros between.
#[cfg(feature = "bench")]
fn summed_header(epoch: u64) -> Vec<u8> {
    let mut header = [0u8; HEADER];
    header[..8].copy_from_slice(MAGIC);
    header[8] = 7;
    header[12..20].copy_from_slice(&epoch.to_be_bytes());
    header[28..32].copy_from_slice(&lsm::Running::new().finish().to_be_bytes());
    let own = checksum(&header[..32]);
    header[32..].copy_from_slice(&own.to_be_bytes());
    let mut bytes = vec![0; COPY + HEADER];
    bytes[..HEADER].copy_from_slice(&header);
    bytes[COPY..].copy_from_slice(&header);
    bytes
}

/// docs/spec/storage/outbox.md, Version: an outbox of format 7 in `files`, as a build before this
/// one wrote it, its `calls` calls each on its own base and `rows` kept rows, every one naming
/// [`MARK`]. Answers its file of calls and where each kept row's frame begins.
#[cfg(feature = "bench")]
fn earlier(
    files: &[Arc<dyn lsm::File>; 4],
    calls: usize,
    rows: usize,
) -> Result<(Vec<u8>, Vec<u64>), StorageError> {
    let mut shelf = Vec::new();
    let mut starts = Vec::with_capacity(rows);
    for (id, value) in drafts(rows, 64, MARK) {
        let mut text = String::new();
        row_payload("probe", "drafts", &id, &mut text, &mut |out| {
            json::write_object(&value, out);
        });
        starts.push(shelf.len() as u64);
        summed(text.as_bytes(), &mut shelf)?;
    }
    files[2].write(0, &shelf).map_err(io)?;
    let mut bytes = summed_header(1);
    for at in 0..calls {
        let row = format!("row{at:06}");
        let mut value = Object::new();
        value.insert("secret", Value::String(format!("{MARK}{at}")));
        let mut text = String::new();
        base_payload("probe", "drafts", &row, &value, &mut text);
        summed(text.as_bytes(), &mut bytes)?;
        text.clear();
        call_head(&format!("call{at:06}"), "probe", "probe:write", &mut text);
        text.push_str("{\"secret\":\"");
        text.push_str(MARK);
        text.push_str(&at.to_string());
        text.push_str("\"}");
        call_inserts(&[], &mut text);
        text.push_str("[[\"drafts\",\"");
        text.push_str(&row);
        text.push_str("\",1,{},[]]]}");
        summed(text.as_bytes(), &mut bytes)?;
    }
    if rows > 0 {
        let index = format!("{{\"kept\":[[\"probe\",0,{}]],\"in\":0}}", shelf.len());
        summed(index.as_bytes(), &mut bytes)?;
    }
    files[0].write(0, &bytes).map_err(io)?;
    Ok((bytes, starts))
}

/// An outbox of an earlier format opened and written again in this one.
#[cfg(feature = "bench")]
fn open_earlier(files: [Arc<dyn lsm::File>; 4]) -> Result<Outbox, StorageError> {
    let mut outbox = Outbox::open(files, keyed())?;
    outbox.upgrade(&[])?;
    Ok(outbox)
}

/// docs/spec/storage/outbox.md, Key: an outbox of format 7 a build before this one wrote, its
/// `n` calls each on a base, and `n` kept rows, every one naming [`MARK`] in plain text.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Upgraded {
    /// Times [`MARK`] lies in the four files before the open, and after it.
    pub before: u64,
    pub after: u64,
    /// Calls and kept rows the open read back whole, then a reopen.
    pub calls: u64,
    pub rows: u64,
    pub reopened: u64,
    /// The bytes of the files of calls before, and after.
    pub summed: u64,
    pub sealed: u64,
    /// Whether two outboxes written again from one format 7 image share an id, and how many of
    /// the two ids are zeros.
    pub shared: u64,
    pub unnamed: u64,
    /// Times [`MARK`] lies in the four files after a reopen that finds the format 7 files a
    /// power cut kept, once synced.
    pub lingered: u64,
}

/// docs/spec/storage/outbox.md, Key
#[cfg(feature = "bench")]
pub fn upgraded(n: usize) -> Result<Upgraded, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "upgraded", &|file| file);
    let all = files()?;
    let (bytes, _) = earlier(&all, n, n)?;
    let mut shelf = vec![0; usize::try_from(all[2].size().map_err(io)?).unwrap_or(0)];
    all[2].read(0, &mut shelf).map_err(io)?;
    let mut report = Upgraded {
        summed: bytes.len() as u64,
        before: plain(&all.each_ref())?,
        ..Upgraded::default()
    };
    let mut outbox = open_earlier(files()?)?;
    let id = outbox.id;
    report.calls = replayed(&mut outbox)?;
    report.rows = readable(&outbox).0;
    report.sealed = outbox.end;
    outbox.sync()?;
    drop(outbox);
    report.after = plain(&all.each_ref())?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    report.reopened = replayed(&mut outbox)? + readable(&outbox).0;
    drop(outbox);
    let twin = lsm::MemoryIo::new();
    let copy = probed(&twin, "upgraded", &|file| file)?;
    earlier(&copy, n, n)?;
    let other = open_earlier(copy)?.id;
    report.shared = u64::from(id == other);
    report.unnamed = u64::from(id == [0; 16]) + u64::from(other == [0; 16]);
    all[0].truncate(0).map_err(io)?;
    all[0].write(0, &bytes).map_err(io)?;
    all[2].truncate(0).map_err(io)?;
    all[2].write(0, &shelf).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.sync()?;
    drop(outbox);
    report.lingered = plain(&all.each_ref())?;
    Ok(report)
}

/// docs/spec/storage/outbox.md, Damaged: a format 7 run of `n` kept rows whose second row's
/// checksum, or with `length` its length, a build before this one found rotted.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Rotted7 {
    /// Kept rows the open that wrote it again read back, and the damaged items it passed.
    pub read: u64,
    pub damaged: u64,
    /// Times [`MARK`] lies in the four files once the open synced.
    pub plain: u64,
    /// Kept rows a reopen read back.
    pub reopened: u64,
}

/// docs/spec/storage/outbox.md, Damaged
#[cfg(feature = "bench")]
pub fn rotted7(n: usize, length: bool) -> Result<Rotted7, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rotted7", &|file| file);
    let all = files()?;
    let (_, starts) = earlier(&all, 0, n)?;
    let at = starts
        .get(1)
        .copied()
        .ok_or_else(|| unreadable("the probe keeps fewer than two rows"))?;
    flip(all[2].as_ref(), if length { at } else { at + 8 + 2 }, 0x40)?;
    let mut outbox = open_earlier(files()?)?;
    outbox.sync()?;
    let (read, _, damaged) = readable(&outbox);
    drop(outbox);
    let plain = plain(&all.each_ref())?;
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(Rotted7 {
        read,
        damaged,
        plain,
        reopened: readable(&outbox).0,
    })
}

/// docs/spec/storage/outbox.md, Key: an outbox of format 7 of `n` calls and `n` kept rows written
/// again in this one, a power cut keeping its format 7 files past the sync that made the new one
/// durable; a reopen, its first fence, settled appends until a compaction lays into the format 7
/// file, `n` live calls, then a sync.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Relaid {
    /// Times [`MARK`] lies in the four files once the reopen's first fence ordered it.
    pub fenced: u64,
    /// The `2n` live calls a reopen after the sync lacks.
    pub lost: u64,
    /// Appends refused on the way.
    pub refused: u64,
}

/// docs/spec/storage/outbox.md, Key
#[cfg(feature = "bench")]
pub fn relaid(n: usize) -> Result<Relaid, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "relaid", &|file| file);
    let all = files()?;
    let (bytes, _) = earlier(&all, n, n)?;
    let mut shelf = vec![0; usize::try_from(all[2].size().map_err(io)?).unwrap_or(0)];
    all[2].read(0, &mut shelf).map_err(io)?;
    let mut outbox = open_earlier(files()?)?;
    outbox.sync()?;
    drop(outbox);
    for (file, image) in [(&all[0], &bytes), (&all[2], &shelf)] {
        file.truncate(0).map_err(io)?;
        file.write(0, image).map_err(io)?;
    }
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.order()?;
    let mut report = Relaid {
        fenced: plain(&all.each_ref())?,
        ..Relaid::default()
    };
    let (laid, mut at) = (outbox.current, 0);
    while outbox.current == laid {
        if at > 10_000 {
            return Err(unreadable("the probe's appends never compacted"));
        }
        churned(&mut outbox, &mut at, &mut report.refused);
    }
    for at in 0..n {
        report.refused += u64::from(outbox.probe(&[marked(n + at)]).is_err());
    }
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    for at in 0..2 * n {
        report.lost += u64::from(!outbox.holds(&format!("call{at:06}"))?);
    }
    Ok(report)
}

/// A file whose reads that reach `[from, to)` fail while `failing`, or at the `transient`th.
#[cfg(feature = "bench")]
struct Unread {
    file: Arc<dyn lsm::File>,
    from: u64,
    to: u64,
    failing: std::sync::atomic::AtomicBool,
    transient: std::sync::atomic::AtomicU64,
    /// The reads that failed.
    failed: std::sync::atomic::AtomicU64,
}

#[cfg(feature = "bench")]
impl Unread {
    fn new(file: &Arc<dyn lsm::File>, from: u64, to: u64) -> Arc<Self> {
        Arc::new(Self {
            file: Arc::clone(file),
            from,
            to,
            failing: std::sync::atomic::AtomicBool::new(false),
            transient: std::sync::atomic::AtomicU64::new(0),
            failed: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// The four files of a probe's outbox in `all`, its first kept file read through `self`.
    fn files(self: &Arc<Self>, all: &[Arc<dyn lsm::File>; 4]) -> [Arc<dyn lsm::File>; 4] {
        self.at(all, 2)
    }

    /// The four files of a probe's outbox in `all`, file `index` read through `self`.
    fn at(
        self: &Arc<Self>,
        all: &[Arc<dyn lsm::File>; 4],
        index: usize,
    ) -> [Arc<dyn lsm::File>; 4] {
        std::array::from_fn(|file| {
            if file == index {
                Arc::clone(self) as Arc<dyn lsm::File>
            } else {
                Arc::clone(&all[file])
            }
        })
    }

    fn fail(&self, failing: bool) {
        self.failing
            .store(failing, std::sync::atomic::Ordering::Release);
    }

    fn failed(&self) -> u64 {
        self.failed.load(std::sync::atomic::Ordering::Acquire)
    }
}

#[cfg(feature = "bench")]
impl lsm::File for Unread {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        let reaches = at < self.to && at + buffer.len() as u64 > self.from;
        if reaches
            && (self.failing.load(std::sync::atomic::Ordering::Acquire)
                || Faults::spent(&self.transient))
        {
            self.failed
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            return Err(Faults::failure());
        }
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Key: a format 7 outbox of `n` calls whose call `n / 2` a byte of
/// rot reached after the open read it, written again in this one, then again once the byte is
/// back. Answers the code the refused upgrade answered, and the calls the retry read back.
#[cfg(feature = "bench")]
pub fn misread(n: usize) -> Result<(&'static str, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "misread", &|file| file);
    let all = files()?;
    let (bytes, _) = earlier(&all, n, 0)?;
    let at = (COPY + HEADER + bytes.len()) as u64 / 2;
    let mut outbox = Outbox::open(files()?, keyed())?;
    flip(all[0].as_ref(), at, 0x40)?;
    let code = outbox
        .upgrade(&[])
        .err()
        .map_or_default(|error| error.code());
    drop(outbox);
    flip(all[0].as_ref(), at, 0x40)?;
    let mut outbox = open_earlier(files()?)?;
    Ok((code, replayed(&mut outbox)?))
}

/// docs/spec/storage/outbox.md, Renames and Damaged: `n` kept rows naming a device id a rename
/// binds, the read of the kept file failing once while the compaction after it writes them again.
/// Answers the appends refused, and the rows a reopen reads through the rename.
#[cfg(feature = "bench")]
pub fn misbound(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "misbound", &|file| file)?;
    let unread = Unread::new(&all[2], 0, u64::MAX);
    let mut outbox = Outbox::open(unread.files(&all), keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut refused = u64::from(
        outbox
            .probe(&[Frame::Bound {
                identity: "probe".to_owned(),
                pairs: vec![("minted".to_owned(), "hosted".to_owned())],
            }])
            .is_err(),
    );
    unread
        .transient
        .store(1, std::sync::atomic::Ordering::Release);
    let (epoch, mut at) = (outbox.epoch, 0);
    while outbox.epoch == epoch {
        if at > 10_000 {
            return Err(unreadable("the probe's appends never compacted"));
        }
        churned(&mut outbox, &mut at, &mut refused);
    }
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(unread.files(&all), keyed())?;
    Ok((refused, readable(&outbox).1))
}

/// docs/spec/storage/outbox.md, Damaged: `n` kept rows of one partition, a row of another, then
/// `n` more of the first, in one keep, the length of the first run's row `n / 2` gone bad, then
/// moved to the other kept file. Answers the rows of the first partition read before the move,
/// and after it.
#[cfg(feature = "bench")]
pub fn misjoined(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "misjoined", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 64, "minted"))?;
    outbox.keep_rows("other", "drafts", &drafts(1, 64, "minted"))?;
    outbox.keep_rows("probe", "notes", &drafts(n, 64, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    flip(file.as_ref(), at, 0x40)?;
    let before = readable(&outbox).0;
    let kept = outbox.index.kept.clone();
    let moved = outbox.move_runs(&kept, false)?;
    outbox.naming = Some(moved);
    outbox.probe(&[])?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok((before, readable(&outbox).0))
}

/// docs/spec/storage/outbox.md, Version: `n` calls compacted into a region. Answers whether the
/// header's region checksum confirms a guess of the region's payloads, taken as they open.
#[cfg(feature = "bench")]
pub fn guessed(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "guessed", &|file| file)?, keyed())?;
    for at in 0..n {
        outbox.probe(&[marked(at)])?;
    }
    outbox.sync()?;
    outbox.rows()?;
    outbox.compact(true)?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    let header = Header::read(file.as_ref(), &outbox.cipher)?
        .header()
        .ok_or_else(|| unreadable("the probe's compaction left no header"))?;
    let form = outbox.form(Place::Calls(outbox.epoch));
    let region = FRAMES as u64 + header.region;
    let mut reader = Reader::new(file, form, FRAMES as u64, region);
    let mut sum = lsm::Running::new();
    while let Some(frame) = reader.frame()? {
        sum.feed(frame.bytes);
    }
    Ok(u64::from(sum.finish() == header.sum))
}

/// docs/spec/storage/outbox.md, Key: a format 7 outbox of `n` calls opened, then a call appended
/// before its upgrade ran. Answers the appends taken, and the calls the upgrade then reads back.
#[cfg(feature = "bench")]
pub fn early(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "early", &|file| file);
    earlier(&files()?, n, 0)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    let taken = u64::from(outbox.probe(&[marked(n)]).is_ok());
    if outbox.upgrade(&[]).is_ok() {
        outbox.sync()?;
    }
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok((taken, replayed(&mut outbox)?))
}

/// Where the `index`th sealed frame of `file` begins.
#[cfg(feature = "bench")]
fn sealed_at(file: &dyn lsm::File, index: usize) -> Result<u64, StorageError> {
    let mut at = 0;
    for _ in 0..index {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += AROUND as u64 + u64::from(u32::from_be_bytes(head));
    }
    Ok(at)
}

/// Churns `outbox` until a compaction ran: answers the appends refused on the way.
#[cfg(feature = "bench")]
fn compacted_once(outbox: &mut Outbox) -> Result<u64, StorageError> {
    let (epoch, mut at, mut refused) = (outbox.epoch, 0, 0);
    while outbox.epoch == epoch {
        if at > 10_000 {
            return Err(unreadable("the probe's appends never compacted"));
        }
        churned(outbox, &mut at, &mut refused);
    }
    Ok(refused)
}

/// docs/spec/storage/outbox.md, Renames and Damaged: M1 of review-wsealoutbox3. `n` kept rows
/// naming a device id a rename binds, row `n / 2`'s length gone bad, then a compaction that
/// writes them again. Answers the appends refused, and the rows a reopen reads through the rename.
#[cfg(feature = "bench")]
pub fn rejoined(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rejoined", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    flip(file.as_ref(), sealed_at(file.as_ref(), n / 2)?, 0x40)?;
    let mut refused = u64::from(
        outbox
            .probe(&[bound_to("probe", "minted", "hosted")])
            .is_err(),
    );
    refused += compacted_once(&mut outbox)?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok((refused, readable(&outbox).1))
}

/// docs/spec/storage/outbox.md, Kept and Damaged: M2 of review-wsealoutbox3. `n` kept rows, row
/// 1's length gone bad, row 0 restored, then `n` more kept. Answers the rows a reopen reads.
#[cfg(feature = "bench")]
pub fn rekept(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "rekept", &|file| file);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    flip(file.as_ref(), sealed_at(file.as_ref(), 1)?, 0x40)?;
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    outbox.shelve("probe", &restored);
    outbox.probe(&[])?;
    outbox.sync()?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "notes", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(files()?, keyed())?;
    Ok(readable(&outbox).0)
}

/// docs/spec/storage/outbox.md, Current and Tail: M3 of review-wsealoutbox3.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Unopened {
    /// Opens refused, of one.
    pub refused: u64,
    /// Of the calls the other file of calls, or the frames before the failed read, hold, those
    /// the open lacks.
    pub lost: u64,
    /// Whether a call settled after that open reads live again once the read no longer fails.
    pub revived: u64,
}

/// docs/spec/storage/outbox.md, Current and Tail: `n` calls in the current file of calls, a read
/// of it failing at an open: in its region (`place` 0, the calls compacted there and still in the
/// other file), past it (1, at call `n / 2`), or in its first header copy (2).
#[cfg(feature = "bench")]
pub fn unopened(n: usize, place: u8) -> Result<Unopened, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unopened", &|file| file)?;
    let mut outbox = Outbox::open(all.clone(), keyed())?;
    let mut starts = Vec::with_capacity(n);
    for at in 0..n {
        starts.push(outbox.probe(&[marked(at)])?);
    }
    outbox.sync()?;
    if place == 0 {
        outbox.rows()?;
        outbox.compact(true)?;
        outbox.sync()?;
    }
    let current = outbox.current;
    drop(outbox);
    let (from, held) = match place {
        0 => (FRAMES as u64 + 10, n),
        1 => (starts.get(n / 2).copied().unwrap_or_default() + 10, n / 2),
        _ => (0, n),
    };
    let unread = Unread::new(&all[current], from, from + 1);
    unread.fail(true);
    let mut report = Unopened::default();
    let Ok(mut outbox) = Outbox::open(unread.at(&all, current), keyed()) else {
        report.refused = 1;
        return Ok(report);
    };
    trusted(&mut outbox, None, &[])?;
    for at in 0..held {
        report.lost += u64::from(!outbox.holds(&format!("call{at:06}"))?);
    }
    outbox.order()?;
    outbox.probe(&[Frame::Settled(vec!["call000000".to_owned()])])?;
    outbox.sync()?;
    drop(outbox);
    unread.fail(false);
    let mut outbox = Outbox::open(unread.at(&all, current), keyed())?;
    trusted(&mut outbox, None, &[])?;
    report.revived = u64::from(outbox.holds("call000000")?);
    Ok(report)
}

/// What the store's open does with an outbox the probe opened: settles each call `answered`
/// names once the outbox reads behind `recorded` (Stale), writes it again or names a file left,
/// and rejoins what a left file read whole holds, settling those `answered` names behind it.
#[cfg(feature = "bench")]
fn trusted(
    outbox: &mut Outbox,
    recorded: Option<(u64, u64)>,
    answered: &[String],
) -> Result<(), StorageError> {
    let stale = recorded.is_some_and(|recorded| outbox.position() < recorded);
    let settled: Vec<String> = if stale {
        outbox
            .calls()?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| answered.contains(id))
            .collect()
    } else {
        Vec::new()
    };
    if !outbox.upgrade(&settled)? && !settled.is_empty() {
        outbox.probe(&[Frame::Settled(settled)])?;
    }
    let behind: Vec<String> = outbox
        .behind(recorded)
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| answered.contains(id))
        .collect();
    outbox.rejoin(&behind)?;
    outbox.order()?;
    Ok(())
}

/// docs/spec/storage/outbox.md, Left: what a probe of a file of calls a read of which fails finds,
/// over an open while it fails, another, then two once it reads.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Unjoined {
    /// Opens refused, of the four.
    pub refused: u64,
    /// Of the calls the frames the open reads hold, those it lacks while the read fails.
    pub missing: u64,
    /// Of every call no one answered, those the first open once it reads lacks.
    pub lost: u64,
    /// A call answered while the read fails, live again once it reads.
    pub revived: u64,
    /// Calls the deployment would run twice: one the store's carry appended again and answered
    /// while the read fails, and one answered before it whose `settled` a power cut tore while
    /// the store kept the position past it (Stale), live once it reads.
    pub twice: u64,
    /// Calls an open after every call was answered holds live: sent again.
    pub again: u64,
}

/// docs/spec/storage/outbox.md, Left: `n` calls in a file of calls, a read of it failing at two
/// opens, then reading: past the region of the current file at call `n / 2` (`place` 0), or once
/// a compaction laid `n` more into a newer file, in that file's region (1) or both its header
/// copies (2). The last call is answered before, its `settled` torn while the store kept the
/// position past it.
#[cfg(feature = "bench")]
pub fn unjoined(n: usize, place: u8) -> Result<Unjoined, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unjoined", &|file| file)?;
    let mut outbox = Outbox::open(all.clone(), keyed())?;
    let mut starts = Vec::with_capacity(2 * n);
    for at in 0..n {
        starts.push(outbox.probe(&[marked(at)])?);
    }
    outbox.sync()?;
    let (total, held) = if place == 0 {
        (n, n / 2)
    } else {
        outbox.rows()?;
        outbox.compact(true)?;
        outbox.sync()?;
        for at in n..2 * n {
            starts.push(outbox.probe(&[marked(at)])?);
        }
        outbox.sync()?;
        (2 * n, n)
    };
    let id = |at: usize| format!("call{at:06}");
    let answered = [id(total - 1)];
    let torn = outbox.probe(&[Frame::Settled(answered.to_vec())])?;
    outbox.sync()?;
    let recorded = outbox.position();
    let current = outbox.current;
    drop(outbox);
    zero(all[current].as_ref(), torn, recorded.1 - torn).map_err(io)?;
    let (from, to) = match place {
        0 => {
            let at = starts.get(n / 2).copied().unwrap_or_default() + 10;
            (at, at + 1)
        }
        1 => (FRAMES as u64 + 10, FRAMES as u64 + 11),
        _ => (0, FRAMES as u64),
    };
    let unread = Unread::new(&all[current], from, to);
    unread.fail(true);
    let files = || unread.at(&all, current);
    let mut report = Unjoined::default();
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused = 1;
        return Ok(report);
    };
    trusted(&mut outbox, Some(recorded), &answered)?;
    for at in 0..held {
        report.missing += u64::from(!outbox.holds(&id(at))?);
    }
    let again = id(total - 2);
    outbox.probe(&[Frame::Settled(vec![id(0)])])?;
    outbox.probe(&[marked(total - 2)])?;
    outbox.probe(&[Frame::Settled(vec![again.clone()])])?;
    outbox.sync()?;
    drop(outbox);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trusted(&mut outbox, Some(recorded), &answered)?;
    outbox.sync()?;
    drop(outbox);
    unread.fail(false);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trusted(&mut outbox, Some(recorded), &answered)?;
    for at in 1..total - 2 {
        report.lost += u64::from(!outbox.holds(&id(at))?);
    }
    report.revived = u64::from(outbox.holds(&id(0))?);
    report.twice = u64::from(outbox.holds(&again)?) + u64::from(outbox.holds(&answered[0])?);
    let live = outbox.ids("probe")?;
    outbox.probe(&[Frame::Settled(live)])?;
    outbox.sync()?;
    drop(outbox);
    let Ok(mut outbox) = Outbox::open(files(), keyed()) else {
        report.refused += 1;
        return Ok(report);
    };
    trusted(&mut outbox, Some(recorded), &answered)?;
    report.again = outbox.ids("probe")?.len() as u64;
    Ok(report)
}

/// docs/spec/storage/outbox.md, Compact: L5 of review-wsealoutbox3. `n` kept rows, all restored,
/// the index naming none landed, then a fence. Answers the bytes the kept files hold after it.
#[cfg(feature = "bench")]
pub fn unretired(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "unretired", &|file| file)?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let mut restored = Vec::new();
    while items.next()?.is_some() {
        restored.push(items.done()?);
    }
    outbox.shelve("probe", &restored);
    outbox.probe(&[])?;
    outbox.order()?;
    Ok(outbox.shelves[0].size().map_err(io)? + outbox.shelves[1].size().map_err(io)?)
}

/// docs/spec/storage/outbox.md, Key and Shelved: a format 7 outbox of `n` calls and `n` kept rows,
/// the read of kept row `n / 2` failing through its upgrade, then reading again before a
/// compaction.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Unread7 {
    /// Opens refused, of one, and the code it answered.
    pub refused: u64,
    pub code: &'static str,
    /// Calls the open read back, and kept rows while the read fails.
    pub calls: u64,
    pub rows: u64,
    /// Times [`MARK`] lies in the four files once the open synced.
    pub plain: u64,
    /// Kept rows a reopen after the compaction reads, and times [`MARK`] then lies in the files.
    pub moved: u64,
    pub sealed: u64,
    /// The appends refused on the way.
    pub appends: u64,
}

/// docs/spec/storage/outbox.md, Key and Shelved
#[cfg(feature = "bench")]
pub fn unread7(n: usize) -> Result<Unread7, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "unread7", &|file| file)?;
    let (_, starts) = earlier(&all, n, n)?;
    let bad = starts
        .get(n / 2)
        .copied()
        .ok_or_else(|| unreadable("the probe keeps too few rows"))?
        + 10;
    let unread = Unread::new(&all[2], bad, bad + 1);
    unread.fail(true);
    let mut report = Unread7::default();
    let mut outbox = match open_earlier(unread.files(&all)) {
        Ok(outbox) => outbox,
        Err(error) => {
            report.refused = 1;
            report.code = error.code();
            return Ok(report);
        }
    };
    outbox.sync()?;
    report.calls = replayed(&mut outbox)?;
    report.rows = readable(&outbox).0;
    report.plain = plain(&all.each_ref())?;
    unread.fail(false);
    report.appends = compacted_once(&mut outbox)?;
    outbox.sync()?;
    drop(outbox);
    let mut outbox = Outbox::open(unread.files(&all), keyed())?;
    outbox.sync()?;
    report.moved = readable(&outbox).0;
    report.sealed = plain(&all.each_ref())?;
    Ok(report)
}

/// docs/spec/storage/outbox.md, Damaged: L7 of review-wsealoutbox3. A format 7 outbox of `n` kept
/// rows, the read of row `n / 2` failing through its upgrade. Answers the reads that failed.
#[cfg(feature = "bench")]
pub fn missed(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let all = probed(&memory, "missed", &|file| file)?;
    let (_, starts) = earlier(&all, 0, n)?;
    let bad = starts
        .get(n / 2)
        .copied()
        .ok_or_else(|| unreadable("the probe keeps too few rows"))?
        + 10;
    let unread = Unread::new(&all[2], bad, bad + 1);
    unread.fail(true);
    drop(open_earlier(unread.files(&all)));
    Ok(unread.failed())
}

/// docs/spec/storage/outbox.md, Key: I2 of review-wsealoutbox3. A format 7 outbox of `n` calls and
/// `n` kept rows opened, then a tidy, a keep and a compaction before its upgrade. Answers those
/// taken, and the calls and rows a reopen after the upgrade reads back.
#[cfg(feature = "bench")]
pub fn unguarded(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "unguarded", &|file| file);
    earlier(&files()?, n, n)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    let mut taken = u64::from(outbox.tidy().is_ok());
    taken += u64::from(outbox.keep_begin().is_ok());
    outbox.rows()?;
    taken += u64::from(outbox.compact(true).is_ok());
    if outbox.upgrade(&[]).is_ok() {
        outbox.sync()?;
    }
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    Ok((taken, replayed(&mut outbox)? + readable(&outbox).0))
}

/// The reads and the writes, syncs, orders and truncates still to land before the one that
/// fails; zero lands every one.
#[cfg(feature = "bench")]
#[derive(Default)]
struct Faults {
    reads: std::sync::atomic::AtomicU64,
    writes: std::sync::atomic::AtomicU64,
}

#[cfg(feature = "bench")]
impl Faults {
    fn spent(left: &std::sync::atomic::AtomicU64) -> bool {
        let now = left.load(std::sync::atomic::Ordering::Acquire);
        if now == 0 {
            return false;
        }
        left.store(now - 1, std::sync::atomic::Ordering::Release);
        now == 1
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn failure() -> lsm::Error {
        lsm::Error::Io {
            file: "outbox".to_owned(),
            detail: "no space left on device".to_owned(),
        }
    }
}

/// A file whose operation [`Faults`] counts down to fails once: a write that fails lands all but
/// its last byte, as a short write does.
#[cfg(feature = "bench")]
struct Faulty {
    file: Arc<dyn lsm::File>,
    faults: Arc<Faults>,
}

#[cfg(feature = "bench")]
impl lsm::File for Faulty {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        if Faults::spent(&self.faults.reads) {
            return Err(Faults::failure());
        }
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if Faults::spent(&self.faults.writes) {
            if let Some((_, landed)) = bytes.split_last() {
                self.file.write(at, landed)?;
            }
            return Err(Faults::failure());
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        if Faults::spent(&self.faults.writes) {
            return Err(Faults::failure());
        }
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        if Faults::spent(&self.faults.writes) {
            return Err(Faults::failure());
        }
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        if Faults::spent(&self.faults.writes) {
            return Err(Faults::failure());
        }
        self.file.truncate(size)
    }
}

#[cfg(feature = "bench")]
fn faulty(
    memory: &lsm::MemoryIo,
    name: &str,
    faults: &Arc<Faults>,
) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
    probed(memory, name, &|file| {
        Arc::new(Faulty {
            file,
            faults: Arc::clone(faults),
        })
    })
}

/// docs/spec/storage/outbox.md, Compact: `n` kept rows, half restored, the move of the rest to
/// the other kept file failing at its third read. Answers the rows still kept a reopen does not
/// read, and whether the move read that far.
#[cfg(feature = "bench")]
pub fn unmoved(n: usize) -> Result<(u64, bool), StorageError> {
    let memory = lsm::MemoryIo::new();
    let faults = Arc::new(Faults::default());
    let mut outbox = Outbox::open(faulty(&memory, "unmoved", &faults)?, keyed())?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let mut items = outbox
        .items("probe")
        .ok_or_else(|| unreadable("the probe kept nothing"))?;
    let (mut restored, mut index) = (Vec::new(), 0);
    while items.next()?.is_some() {
        index += 1;
        if index % 2 == 0 {
            restored.push(items.done()?);
        }
    }
    let kept = (n - restored.len()) as u64;
    faults.reads.store(3, std::sync::atomic::Ordering::Release);
    outbox.shelve("probe", &restored);
    let moved = faults.reads.load(std::sync::atomic::Ordering::Acquire) == 0;
    faults.reads.store(0, std::sync::atomic::Ordering::Release);
    outbox.probe(&[])?;
    outbox.sync()?;
    drop(outbox);
    let outbox = Outbox::open(faulty(&memory, "unmoved", &faults)?, keyed())?;
    Ok((kept.saturating_sub(readable(&outbox).0), moved))
}

/// docs/spec/storage/outbox.md, Key: a format 7 outbox of `n` calls and `n` kept rows opened with
/// each write, sync, order and truncate of its upgrade failing in turn, then opened again.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Reupgraded {
    /// The opens refused, the failures an open absorbed, the retries that opened, and the calls
    /// and rows those retries lost.
    pub points: u64,
    pub absorbed: u64,
    pub opened: u64,
    pub lost: u64,
    /// The codes the refusals answered.
    pub codes: Vec<&'static str>,
}

/// docs/spec/storage/outbox.md, Key
#[cfg(feature = "bench")]
pub fn reupgraded(n: usize) -> Result<Reupgraded, StorageError> {
    let mut report = Reupgraded::default();
    for point in 1.. {
        if point > 10_000 {
            return Err(unreadable("the probe's upgrade never ran out of writes"));
        }
        let memory = lsm::MemoryIo::new();
        let faults = Arc::new(Faults::default());
        earlier(&faulty(&memory, "reupgraded", &faults)?, n, n)?;
        faults
            .writes
            .store(point, std::sync::atomic::Ordering::Release);
        let refused = open_earlier(faulty(&memory, "reupgraded", &faults)?).err();
        let spent = faults.writes.load(std::sync::atomic::Ordering::Acquire) == 0;
        faults.writes.store(0, std::sync::atomic::Ordering::Release);
        let Some(error) = refused else {
            if spent {
                report.absorbed += 1;
                continue;
            }
            break;
        };
        report.points += 1;
        if !report.codes.contains(&error.code()) {
            report.codes.push(error.code());
        }
        let Ok(mut outbox) = open_earlier(faulty(&memory, "reupgraded", &faults)?) else {
            continue;
        };
        report.opened += 1;
        let read = replayed(&mut outbox)? + readable(&outbox).0;
        report.lost += (2 * n as u64).saturating_sub(read);
    }
    Ok(report)
}

/// docs/spec/storage/outbox.md, Current: a compaction's lay of calls `a`, `b` and `c` a power cut
/// undid, then one of `a`, `c` and `d` into the same file under the same epoch once `b` settled,
/// a power cut keeping the first lay's frame where the second laid its second. Answers the
/// settled calls a reopen reads live and the live calls it lacks.
#[cfg(feature = "bench")]
pub fn mixed() -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let files = || probed(&memory, "mixed", &|file| file);
    let call = |id: &str| Frame::Call {
        id: id.to_owned(),
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: "{}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    };
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[call("calla"), call("callb"), call("callc")])?;
    outbox.sync()?;
    let durable = images(&outbox)?;
    outbox.rows()?;
    outbox.compact(true)?;
    let laid = Arc::clone(&outbox.files[outbox.current]);
    let mut first = vec![0; usize::try_from(laid.size().map_err(io)?).unwrap_or(0)];
    laid.read(0, &mut first).map_err(io)?;
    power_cut(&outbox, &durable)?;
    drop(outbox);
    let mut outbox = Outbox::open(files()?, keyed())?;
    outbox.probe(&[Frame::Settled(vec!["callb".to_owned()]), call("calld")])?;
    outbox.sync()?;
    outbox.rows()?;
    outbox.compact(true)?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    let region = outbox.end - FRAMES as u64;
    drop(outbox);
    let each = usize::try_from(region / 3).unwrap_or(0);
    let second = FRAMES + each;
    let kept = first
        .get(second..second + each)
        .ok_or_else(|| unreadable("the probe's first lay is short"))?;
    file.write(second as u64, kept).map_err(io)?;
    let mut outbox = Outbox::open(files()?, keyed())?;
    let revived = u64::from(outbox.holds("callb")?);
    let mut lost = 0;
    for id in ["calla", "callc", "calld"] {
        lost += u64::from(!outbox.holds(id)?);
    }
    Ok((revived, lost))
}

/// docs/spec/storage/outbox.md, Stale: writes the current file of calls `files` hold again as
/// format 7, its epoch kept and each frame as it reads, but every `settled` frame dropped: the
/// file a build before this one left once a power cut tore its settlements. Answers the frames
/// dropped.
#[cfg(feature = "bench")]
pub(crate) fn unsettle(
    files: [Arc<dyn lsm::File>; 4],
    cipher: Arc<Cipher>,
) -> Result<u64, StorageError> {
    let outbox = Outbox::open(files, cipher)?;
    let file = Arc::clone(&outbox.files[outbox.current]);
    let form = outbox.form(Place::Calls(outbox.epoch));
    let mut reader = Reader::new(Arc::clone(&file), form, outbox.begin(), outbox.end);
    let mut bytes = summed_header(outbox.epoch);
    let mut dropped = 0;
    while let Some(frame) = reader.frame()? {
        let payload = frame.payload();
        if matches!(Written::decode(payload)?, Written::Settled(_)) {
            dropped += 1;
            continue;
        }
        summed(payload, &mut bytes)?;
    }
    let other = Arc::clone(&outbox.files[1 - outbox.current]);
    drop(outbox);
    file.truncate(0).map_err(io)?;
    file.write(0, &bytes).map_err(io)?;
    other.truncate(0).map_err(io)?;
    Ok(dropped)
}
