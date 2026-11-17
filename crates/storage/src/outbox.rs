//! The outbox: every replicated write the deployment has not answered, as the plain Convex call
//! it was, in a format frozen for good (docs/spec/storage/outbox.md, Frozen). It lives in files
//! beside the store's pool and never in the engine, so no change to the store's layout, the
//! engine's files, the wire or the pack can make it unreadable: a version that cannot read the
//! store reads its outbox, resets the store and replays each call. Only this module reads or
//! writes the format, and it reads nothing of the store. It is the store's outbox of unsent
//! writes, not the core's queue of answers (`crates/kernel/src/outbox.rs`).
//!
//! A file of calls is two headers, then frames. The header names the format's version, the file's
//! epoch and the region of frames a compaction wrote, with that region's checksum; the frames
//! after the region are appends, each with its own checksum, read until the first that does not
//! hold. The current file is the one with the highest epoch whose header and region hold. What an
//! emptying keeps lies in the two kept files, reached only through the kept index the current file
//! holds, so an open reads none of it.

use std::borrow::Cow;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value};

use crate::error::StorageError;
use crate::json;
use crate::push::Image;

/// The format's version this build writes; it reads this one and `READ`.
const VERSION: u8 = 7;
/// docs/spec/storage/outbox.md, Version
const READ: u8 = 6;
const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// Magic, version, three zero bytes, epoch, region length, region checksum, header checksum.
const HEADER: usize = 36;
/// docs/spec/storage/outbox.md, Version
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const COPY: usize = 16 * 1024;
#[cfg_attr(
    not(feature = "bench"),
    expect(unreachable_pub, reason = "the bench alone reads it")
)]
pub const FRAMES: usize = COPY + HEADER;
/// A frame's length and checksum, before its payload.
const FRAME: usize = 8;
/// Bytes of zeros the current file holds past its last frame, so an append grows no file
/// (docs/spec/storage/maintenance.md, Growth): one WebAssembly page, bounding what an open reads
/// past the frames and the dead bytes a compaction waits for.
pub(crate) const RESERVE: usize = 64 * 1024;
/// The bytes one read or write of an outbox file takes, unless one frame is longer.
const PIECE: usize = 64 * 1024;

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
    StorageError::Engine(error)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn indeterminate() -> StorageError {
    crate::keyspace::engine(lsm::Error::Indeterminate)
}

/// One record the store stages for the outbox.
#[derive(Clone)]
pub(crate) enum Frame {
    /// A replicated write the store committed: its mutation id, the identity partition it was
    /// written in, the function's path, its arguments as Convex JSON, the ids of the rows its
    /// run inserted, by table, in order, and the plain values its run left in each row it wrote,
    /// whole: the outbox holds each as what it changed against its row's base.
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

/// docs/spec/storage/outbox.md, Shelved
#[derive(Clone, Default)]
struct Kept {
    file: usize,
    runs: Vec<Run>,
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
    /// The frame's text in `out`, a call's arguments and images left at the places it answers.
    fn payload(&self, out: &mut String) -> [(usize, &str); 2] {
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
                return [(at_args, args), (at_images, images)];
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
                out.push_str("{\"kept\":[");
                for (index, run) in kept.runs.iter().enumerate() {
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
                out.push_str("],\"in\":");
                out.push(if kept.file == 0 { '0' } else { '1' });
                out.push('}');
            }
        }
        [(0, ""), (0, "")]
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
            let runs = json::array(runs)?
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
                .collect::<Result<_, StorageError>>()?;
            return Ok(Written::Kept(Cow::Owned(Kept { file, runs })));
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

fn seal(frame: &mut [u8]) -> Result<(), StorageError> {
    let length = u32::try_from(frame.len() - FRAME).map_err(|_| oversized())?;
    let sum = checksum(&frame[FRAME..]);
    frame[..4].copy_from_slice(&length.to_be_bytes());
    frame[4..FRAME].copy_from_slice(&sum.to_be_bytes());
    Ok(())
}

/// Appends a frame to `out`, its payload what `payload` writes, and answers where it begins:
/// eight zero bytes stand for its length and checksum until [`sealed`] writes them.
fn framed(out: &mut String, payload: &mut dyn FnMut(&mut String)) -> usize {
    let at = out.len();
    out.push_str("\0\0\0\0\0\0\0\0");
    payload(out);
    at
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
    epoch: u64,
    region: u64,
    sum: u32,
}

impl Header {
    fn encode(&self) -> [u8; HEADER] {
        let mut out = [0u8; HEADER];
        out[..8].copy_from_slice(MAGIC);
        out[8] = VERSION;
        out[12..20].copy_from_slice(&self.epoch.to_be_bytes());
        out[20..28].copy_from_slice(&self.region.to_be_bytes());
        out[28..32].copy_from_slice(&self.sum.to_be_bytes());
        let own = checksum(&out[..32]);
        out[32..].copy_from_slice(&own.to_be_bytes());
        out
    }

    fn write(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let bytes = self.encode();
        file.write(0, &bytes)?;
        file.write(COPY as u64, &bytes)
    }

    /// docs/spec/storage/outbox.md, Current
    fn read(file: &dyn lsm::File) -> Result<Option<Self>, StorageError> {
        let mut failed = None;
        for at in [0, COPY as u64] {
            let mut head = [0; HEADER];
            match file.read(at, &mut head) {
                Ok(read) => {
                    if let Some(header) = Self::decode(&head[..read])? {
                        return Ok(Some(header));
                    }
                }
                Err(error) => failed = Some(error),
            }
        }
        failed.map_or(Ok(None), |error| Err(io(error)))
    }

    /// docs/spec/storage/outbox.md, Current
    fn mend(&self, file: &dyn lsm::File) {
        let bytes = self.encode();
        for at in [0, COPY as u64] {
            let mut head = [0; HEADER];
            let whole = file.read(at, &mut head).is_ok_and(|read| read == HEADER);
            if !whole || head != bytes {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a header copy not mended is read past: the other copy holds the \
                        header"
                )]
                file.write(at, &bytes).ok();
            }
        }
    }

    /// The header `bytes` begin with: `None` for a copy that holds none (empty, torn, or never
    /// written), and a refusal for one of a version this build does not read.
    fn decode(bytes: &[u8]) -> Result<Option<Self>, StorageError> {
        let Some(head) = bytes.get(..HEADER) else {
            return Ok(None);
        };
        let word =
            |at: usize| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let long = |at: usize| (u64::from(word(at)) << 32) | u64::from(word(at + 4));
        if &head[..8] != MAGIC || checksum(&head[..32]) != word(32) {
            return Ok(None);
        }
        if !matches!(head[8], VERSION | READ) || head[9..12] != [0, 0, 0] {
            return Err(unreadable(&format!(
                "version {} is not one this build reads",
                head[8]
            )));
        }
        Ok(Some(Self {
            epoch: long(12),
            region: long(20),
            sum: word(28),
        }))
    }
}

/// A file read forward a window at a time, no further than `limit`.
struct Reader {
    file: Arc<dyn lsm::File>,
    buffer: Vec<u8>,
    from: u64,
    start: usize,
    limit: u64,
    /// docs/spec/storage/outbox.md, Damaged: a kept file's failed read is damage.
    kept: bool,
}

impl Reader {
    fn new(file: Arc<dyn lsm::File>, at: u64, limit: u64) -> Self {
        Self {
            file,
            buffer: Vec::new(),
            from: at,
            start: 0,
            limit,
            kept: false,
        }
    }

    fn at(&self) -> u64 {
        self.from + self.start as u64
    }

    fn seek(&mut self, at: u64, limit: u64) {
        self.limit = limit;
        let end = self.from + self.buffer.len() as u64;
        if (self.from..=end).contains(&at) {
            self.start = usize::try_from(at - self.from).unwrap_or(usize::MAX);
        } else {
            self.buffer.clear();
            self.from = at;
            self.start = 0;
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
        self.buffer.resize(need.max(PIECE).min(left), 0);
        let read = match self.file.read(at + held as u64, &mut self.buffer[held..]) {
            Ok(read) => read,
            Err(_) if self.kept => 0,
            Err(error) => return Err(io(error)),
        };
        self.buffer.truncate(held + read);
        Ok(self.buffer.len() >= need)
    }

    fn frame(&mut self) -> Result<Option<(u64, &[u8])>, StorageError> {
        let Some(length) = self.head()? else {
            return Ok(None);
        };
        if !self.fill(FRAME + length)? {
            return Ok(None);
        }
        let begin = self.start;
        let frame = &self.buffer[begin..begin + FRAME + length];
        let sum = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
        if checksum(&frame[FRAME..]) != sum {
            return Ok(None);
        }
        let at = self.at();
        self.start += FRAME + length;
        Ok(Some((at, &self.buffer[begin..begin + FRAME + length])))
    }

    fn end_run(&mut self) {
        self.seek(self.limit, self.limit);
    }

    fn pass(&mut self) -> Result<bool, StorageError> {
        let Some(length) = self.head()? else {
            return Ok(false);
        };
        let at = self.at() + (FRAME + length) as u64;
        if at > self.limit {
            return Ok(false);
        }
        self.seek(at, self.limit);
        Ok(true)
    }

    fn head(&mut self) -> Result<Option<usize>, StorageError> {
        if !self.fill(FRAME)? {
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
    fn new(file: &'f dyn lsm::File, at: u64, size: usize) -> Self {
        Self {
            file,
            at,
            buffer: Vec::with_capacity(size.min(PIECE)),
        }
    }

    fn end(&self) -> u64 {
        self.at + self.buffer.len() as u64
    }

    fn push(&mut self, mut bytes: &[u8]) -> Result<(), lsm::Error> {
        while !bytes.is_empty() {
            let (take, rest) = bytes.split_at((PIECE - self.buffer.len()).min(bytes.len()));
            self.buffer.extend_from_slice(take);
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

    fn spliced(&mut self, bytes: &[u8], splices: &[(usize, &str)]) -> Result<(), lsm::Error> {
        let mut from = 0;
        for &(place, text) in splices {
            self.push(&bytes[from..place])?;
            self.push(text.as_bytes())?;
            from = place;
        }
        self.push(&bytes[from..])
    }
}

/// Frames written forward from `at` a piece at a time, summed when `sum` is kept.
struct Writer<'f> {
    pieces: Pieces<'f>,
    text: String,
    sum: Option<lsm::Running>,
}

impl<'f> Writer<'f> {
    fn new(file: &'f dyn lsm::File, at: u64, summed: bool) -> Self {
        Self {
            pieces: Pieces::new(file, at, 0),
            text: String::new(),
            sum: summed.then(lsm::Running::new),
        }
    }

    fn end(&self) -> u64 {
        self.pieces.end()
    }

    fn written(&mut self, frame: &Written<'_>) -> Result<(u64, u64), StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        let splices = frame.payload(&mut text);
        let laid = self.laid(&text, &splices);
        self.text = text;
        laid
    }

    fn plain(&mut self, payload: &mut dyn FnMut(&mut String)) -> Result<(u64, u64), StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        payload(&mut text);
        let laid = self.laid(&text, &[]);
        self.text = text;
        laid
    }

    fn laid(&mut self, text: &str, splices: &[(usize, &str)]) -> Result<(u64, u64), StorageError> {
        let text = text.as_bytes();
        let long: usize = splices.iter().map(|(_, text)| text.len()).sum();
        let size = text.len() + long;
        let length = u32::try_from(size).map_err(|_| oversized())?;
        let mut sum = lsm::Running::new();
        each_part(text, splices, &mut |part| sum.feed(part));
        let mut head = [0; FRAME];
        head[..4].copy_from_slice(&length.to_be_bytes());
        head[4..].copy_from_slice(&sum.finish().to_be_bytes());
        if let Some(sum) = &mut self.sum {
            sum.feed(&head);
            each_part(text, splices, &mut |part| sum.feed(part));
        }
        let at = self.end();
        self.pieces.push(&head).map_err(io)?;
        self.pieces.spliced(text, splices).map_err(io)?;
        Ok((at, (FRAME + size) as u64))
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.flush()?;
        if bytes.is_empty() {
            return Ok(());
        }
        self.pieces.file.write(self.pieces.at, bytes).map_err(io)?;
        if let Some(sum) = &mut self.sum {
            sum.feed(bytes);
        }
        self.pieces.at += bytes.len() as u64;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), StorageError> {
        self.pieces.flush().map_err(io)
    }
}

fn each_part(text: &[u8], splices: &[(usize, &str)], work: &mut dyn FnMut(&[u8])) {
    let mut from = 0;
    for &(place, spliced) in splices {
        work(&text[from..place]);
        work(spliced.as_bytes());
        from = place;
    }
    work(&text[from..]);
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
    fn new(file: Arc<dyn lsm::File>, runs: Vec<(u64, u64)>, identity: &str) -> Self {
        let mut reader = Reader::new(file, 0, 0);
        reader.kept = true;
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
            let Some((_, frame)) = self.reader.frame()? else {
                if !self.reader.pass()? {
                    self.reader.end_run();
                }
                self.damaged.push((at, self.reader.at() - at));
                continue;
            };
            let Ok(keep) = Keep::decode(&frame[FRAME..], &self.identity, self.whole) else {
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
        let Some((_, frame)) = self.reader.frame()? else {
            return Err(unreadable("a kept file's chunk is cut short"));
        };
        let payload = &frame[FRAME..];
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
                self.rest = self
                    .rest
                    .saturating_sub(self.reader.at() - at - FRAME as u64);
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
    at: u64,
    length: u64,
    bases: Vec<usize>,
}

/// Where a base frame lies in the current file, how many live calls stand on it (one no live
/// call stands on is dead), and its row.
struct Base {
    at: u64,
    length: u64,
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
}

/// Where a row's newest base lies, and its fields: docs/spec/storage/outbox.md, Placed.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) epoch: u64,
    pub(crate) at: u64,
    pub(crate) length: u64,
    pub(crate) fields: Vec<(String, value::Digest)>,
}

impl Placed {
    fn new(epoch: u64, at: u64, length: u64, base: &Object) -> Self {
        Self {
            epoch,
            at,
            length,
            fields: base
                .iter()
                .map(|(field, value)| (field.to_owned(), digest(value)))
                .collect(),
        }
    }
}

fn digest(value: &Value) -> value::Digest {
    let mut hasher = value::Hasher::new(value::Domain::PLAIN);
    hasher.value(value);
    hasher.finish()
}

/// What holds each [`Placed`] outside the outbox, which reads nothing of the store itself.
pub(crate) trait Placing {
    fn placed(&mut self, row: &Row) -> Result<Option<Placed>, StorageError>;
    fn place(&mut self, row: &Row, placed: Placed);
    fn clear(&mut self) -> bool;
}

pub(crate) struct Unplaced;

impl Placing for Unplaced {
    fn placed(&mut self, _: &Row) -> Result<Option<Placed>, StorageError> {
        Ok(None)
    }

    fn place(&mut self, _: &Row, _: Placed) {}

    fn clear(&mut self) -> bool {
        false
    }
}

/// What the current file of calls holds, by the frames read or written into it.
#[derive(Default)]
struct Index {
    rows: Option<Rows>,
    bound: FxHashMap<String, String>,
    /// The partitions renames were bound in since the region was written.
    renamed: FxHashSet<String>,
    rewrites: u64,
    kept: Kept,
    listed: u64,
    /// Bytes of the live calls' frames, the bases they stand on and a kept index naming any
    /// run, and of everything else past the header; without `rows`, a settled call's are its
    /// share of `live` (docs/spec/storage/outbox.md, Compact).
    live: u64,
    dead: u64,
    calls: u64,
    /// docs/spec/storage/outbox.md, Compact
    waits: u64,
}

impl Index {
    fn scanning() -> Self {
        Self {
            rows: Some(Rows::default()),
            ..Self::default()
        }
    }

    /// Takes a frame lying at `at` into the index.
    fn take(&mut self, frame: Written<'_>, at: u64, length: u64) -> Result<(), StorageError> {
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
                        .map(|(table, row, written)| (table.as_str(), row.as_str(), *written)),
                    at,
                    length,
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
                    at,
                    length,
                );
                Ok(())
            }
            Written::Settled(ids) => {
                self.take_settled(&ids, length);
                Ok(())
            }
            Written::Bound { identity, pairs } => {
                self.take_bound(&identity, &pairs, length);
                Ok(())
            }
            Written::Kept(kept) => {
                self.take_kept(kept.into_owned(), length);
                Ok(())
            }
        }
    }

    /// Takes a frame an append wrote at `at` into the index.
    fn taken(&mut self, taken: Taken<'_>, at: u64, length: u64) -> Result<(), StorageError> {
        match taken {
            Taken::Base(row, _) => {
                self.take_base(row, at, length);
                Ok(())
            }
            Taken::Call {
                id,
                identity,
                images,
            } => self.take_call(
                id,
                identity,
                &mut images.iter().map(|image| match image {
                    Image::Value { table, row_id, .. } => (table.as_str(), row_id.as_str(), true),
                    Image::Deleted { table, row_id } => (table.as_str(), row_id.as_str(), false),
                }),
                at,
                length,
            ),
            Taken::Settled(ids) => {
                self.take_settled(ids, length);
                Ok(())
            }
            Taken::Bound(identity, pairs) => {
                self.take_bound(identity, pairs, length);
                Ok(())
            }
            Taken::Kept(kept) => {
                self.take_kept(kept.clone(), length);
                Ok(())
            }
        }
    }

    /// Takes call `id` of `identity`'s partition into the index, standing on the newest base of
    /// each row `rows` names it wrote, by table and id, rather than deleted.
    fn take_call(
        &mut self,
        id: &str,
        identity: &str,
        rows: &mut dyn Iterator<Item = (&str, &str, bool)>,
        at: u64,
        length: u64,
    ) -> Result<(), StorageError> {
        let Some(held) = &mut self.rows else {
            self.live += length;
            self.calls += 1;
            return Ok(());
        };
        // A call appended again stands where it first stood; its later frame is dead.
        if held.at.contains_key(id) {
            self.dead += length;
            return Ok(());
        }
        let mut bases = Vec::new();
        for (table, row, written) in rows {
            if !written {
                continue;
            }
            let base = *held
                .newest
                .get(&(identity.to_owned(), table.to_owned(), row.to_owned()))
                .ok_or_else(|| unreadable("an image stands on no base"))?;
            let stood = &mut held.bases[base];
            stood.uses += 1;
            if stood.uses == 1 {
                self.dead -= stood.length;
                self.live += stood.length;
            }
            bases.push(base);
        }
        self.live += length;
        self.calls += 1;
        held.at.insert(id.to_owned(), held.calls.len());
        held.calls.push(Some(Call {
            id: id.to_owned(),
            identity: identity.to_owned(),
            at,
            length,
            bases,
        }));
        Ok(())
    }

    fn take_base(&mut self, row: Row, at: u64, length: u64) {
        let Some(held) = &mut self.rows else {
            self.live += length;
            return;
        };
        self.dead += length;
        held.newest.insert(row.clone(), held.bases.len());
        held.bases.push(Base {
            at,
            length,
            uses: 0,
            row,
        });
    }

    fn take_settled(&mut self, ids: &[String], length: u64) {
        self.dead += length;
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
            let Some(call) = held
                .at
                .remove(id)
                .and_then(|index| held.calls[index].take())
            else {
                continue;
            };
            self.calls -= 1;
            self.live -= call.length;
            self.dead += call.length;
            for base in call.bases {
                let stood = &mut held.bases[base];
                stood.uses -= 1;
                if stood.uses == 0 {
                    self.live -= stood.length;
                    self.dead += stood.length;
                }
            }
        }
    }

    fn take_bound(&mut self, identity: &str, pairs: &[(String, String)], length: u64) {
        self.dead += length;
        if pairs.is_empty() {
            return;
        }
        if self.renamed.insert(identity.to_owned()) {
            self.rewrites = self.rewriting(&self.kept);
        }
        self.bound.extend(pairs.iter().cloned());
    }

    /// docs/spec/storage/outbox.md, Shelved
    fn take_kept(&mut self, kept: Kept, length: u64) {
        if !self.kept.runs.is_empty() {
            self.live -= self.listed;
            self.dead += self.listed;
        }
        if kept.runs.is_empty() {
            self.dead += length;
        } else {
            self.live += length;
        }
        self.rewrites = self.rewriting(&kept);
        self.kept = kept;
        self.listed = length;
    }

    fn rewriting(&self, kept: &Kept) -> u64 {
        kept.runs
            .iter()
            .filter(|run| self.renamed.contains(&run.identity))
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
}

/// Reads every frame of `file` past its header, a window at a time, once its region holds:
/// `None` for a region that does not. A frame of the region whose kind this version does not hold
/// refuses the open only once the region is found to hold.
fn scan(
    file: &Arc<dyn lsm::File>,
    header: &Header,
    size: u64,
) -> Result<Option<Scanned>, StorageError> {
    let region = (FRAMES as u64).saturating_add(header.region);
    let mut reader = Reader::new(Arc::clone(file), FRAMES as u64, size);
    let mut index = Index::scanning();
    let mut sum = lsm::Running::new();
    let mut refused = None;
    let mut checked = false;
    while let Some((at, frame)) = reader.frame()? {
        let length = frame.len() as u64;
        if !checked {
            if at >= region {
                if at != region || sum.finish() != header.sum {
                    return Ok(None);
                }
                if let Some(error) = refused {
                    return Err(error);
                }
                checked = true;
            } else if at + length > region {
                return Ok(None);
            } else {
                sum.feed(frame);
            }
        }
        if refused.is_none() {
            let taken = Written::decode(&frame[FRAME..])
                .and_then(|written| index.take(written, at, length));
            if let Err(error) = taken {
                if checked {
                    return Err(error);
                }
                refused = Some(error);
            }
        }
    }
    let end = reader.at();
    if !checked && (end != region || sum.finish() != header.sum) {
        return Ok(None);
    }
    if let Some(error) = refused {
        return Err(error);
    }
    Ok(Some(Scanned {
        index,
        end,
        last: reader.last_nonzero()?,
    }))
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
pub(crate) struct Outbox {
    files: [Arc<dyn lsm::File>; 2],
    shelves: [Arc<dyn lsm::File>; 2],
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
    /// Whether frames were written since the last sync, and whether the current file has been
    /// synced since it became current: until then the other file is what a power cut falls back
    /// to, so no compaction may overwrite it.
    written: bool,
    durable: bool,
    /// docs/spec/storage/outbox.md, Compact
    pinned: [bool; 2],
    /// docs/spec/storage/outbox.md, Index
    holding: bool,
    /// docs/spec/storage/outbox.md, Placed: the epoch of the places the store holds.
    placed: u64,
    #[cfg(feature = "bench")]
    memo: FxHashMap<Row, Placed>,
}

impl Outbox {
    /// Reads the outbox `files` hold: the current file's live calls, bindings and kept index.
    pub(crate) fn open(files: [Arc<dyn lsm::File>; 4]) -> Result<Self, StorageError> {
        let [first, second, kept, other] = files;
        let files = [first, second];
        let shelves = [kept, other];
        let mut headers = Vec::with_capacity(2);
        for (index, file) in files.iter().enumerate() {
            if let Some(header) = Header::read(file.as_ref())? {
                headers.push((index, header));
            }
        }
        headers.sort_unstable_by_key(|(_, header)| std::cmp::Reverse(header.epoch));
        let filled = [
            shelves[0].size().map_err(io)?,
            shelves[1].size().map_err(io)?,
        ];
        let mut outbox = Self {
            files,
            shelves,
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
            written: false,
            durable: false,
            pinned: [true; 2],
            holding: false,
            placed: 0,
            #[cfg(feature = "bench")]
            memo: FxHashMap::default(),
        };
        for (index, header) in headers {
            let size = outbox.files[index].size().map_err(io)?;
            let Some(scanned) = scan(&outbox.files[index], &header, size)? else {
                continue;
            };
            outbox.current = index;
            outbox.epoch = header.epoch;
            outbox.end = scanned.end;
            outbox.held = size;
            outbox.index = scanned.index;
            outbox.holding = true;
            header.mend(outbox.files[index].as_ref());
            outbox.cut(scanned.last)?;
            // docs/spec/storage/outbox.md, Order
            outbox.written = true;
            for (file, retired) in outbox.retired.iter_mut().enumerate() {
                *retired = outbox.index.kept.runs.is_empty() || file != outbox.index.kept.file;
            }
            break;
        }
        Ok(outbox)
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

    /// Appends `frames` a piece at a time at the current file's end, after compacting the file once its
    /// dead bytes weigh as much as its live ones and a sync has made it the one a power cut keeps,
    /// and answers where they begin; a kept index waiting to be written goes first. A call's image
    /// of a row with no base in its partition writes the row's base first; every other is written
    /// as what it changed against its row's newest base, which `placing` finds. The write is its
    /// last step that can fail, so a failed append takes nothing into the index
    /// (docs/spec/storage/outbox.md, Withdrawn); what it answers lies past a kept index (Order).
    pub(crate) fn append(
        &mut self,
        frames: &[Frame],
        placing: &mut dyn Placing,
    ) -> Result<u64, StorageError> {
        if frames.is_empty() && self.naming.is_none() {
            return Ok(self.end);
        }
        if self.end == 0 {
            self.start()?;
        } else {
            self.tidy()?;
        }
        if frames.is_empty() && self.naming.is_none() {
            return Ok(self.end);
        }
        let clearing = self.placed != self.epoch && placing.clear();
        let naming = self.naming.clone();
        let (
            Sealed {
                bytes,
                spliced,
                laid,
                size,
            },
            taken,
        ) = self.stage(naming.as_ref(), frames, placing)?.seal()?;
        let file = self.files[self.current].as_ref();
        let mut pieces = Pieces::new(file, self.end, usize::try_from(size).unwrap_or(PIECE));
        if let Err(error) = pieces
            .spliced(&bytes, &spliced)
            .and_then(|()| pieces.flush())
        {
            return Err(self.withdraw(self.end + size, error));
        }
        self.written = true;
        if clearing {
            self.placed = self.epoch;
        }
        let base = self.end;
        let first = laid
            .get(usize::from(naming.is_some()))
            .map_or(size, |&(at, _)| at);
        for (taken, &(at, length)) in taken.into_iter().zip(&laid) {
            if let Taken::Base(row, whole) = &taken {
                placing.place(row, Placed::new(self.epoch, base + at, length, whole));
            }
            self.index.taken(taken, base + at, length)?;
        }
        self.end = base + size;
        self.held = self.held.max(self.end);
        if naming.is_some() {
            self.named();
        }
        Ok(base + first)
    }

    fn named(&mut self) {
        self.naming = None;
        self.named = 0;
        self.pinned[self.index.kept.file] |= !self.index.kept.runs.is_empty();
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
        struct Memo<'a>(&'a mut FxHashMap<Row, Placed>);
        impl Placing for Memo<'_> {
            fn placed(&mut self, row: &Row) -> Result<Option<Placed>, StorageError> {
                Ok(self.0.get(row).cloned())
            }

            fn place(&mut self, row: &Row, placed: Placed) {
                self.0.insert(row.clone(), placed);
            }

            fn clear(&mut self) -> bool {
                self.0.clear();
                true
            }
        }
        let mut memo = std::mem::take(&mut self.memo);
        let appended = self.append(frames, &mut Memo(&mut memo));
        self.memo = memo;
        appended
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(crate) fn tidy(&mut self) -> Result<(), StorageError> {
        if self.end == 0 || !self.index.due(self.end) {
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
        self.compact()
    }

    /// Cuts what a failed write meant to lay from the current file's end to `to`
    /// (docs/spec/storage/outbox.md, Withdrawn): answers `error`, or an indeterminate outcome.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdraw(&mut self, to: u64, error: lsm::Error) -> StorageError {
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
                io(error)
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

    fn stage<'f>(
        &self,
        naming: Option<&'f Kept>,
        frames: &'f [Frame],
        placing: &mut dyn Placing,
    ) -> Result<Staged<'f>, StorageError> {
        let count = frames.len() + 1;
        let mut staged = Staged {
            text: String::new(),
            starts: Vec::with_capacity(count),
            spliced: Vec::new(),
            taken: Vec::with_capacity(count),
            fresh: FxHashMap::default(),
        };
        if let Some(kept) = naming {
            staged.frame(&mut |out| {
                Written::Kept(Cow::Borrowed(kept)).payload(out);
            });
            staged.taken.push(Taken::Kept(kept));
        }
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
                    let shown = self.shown(identity, images, &mut staged, placing)?;
                    staged.starts.push(framed(&mut staged.text, &mut |out| {
                        call_head(id, identity, path, out);
                    }));
                    staged.splice(args);
                    let out = &mut staged.text;
                    call_inserts(inserts, out);
                    out.push('[');
                    for (index, image) in shown.iter().enumerate() {
                        if index > 0 {
                            out.push(',');
                        }
                        image.write(out);
                    }
                    out.push(']');
                    if let Some(receipt) = receipt {
                        receipt.payload(out);
                    }
                    out.push('}');
                    staged.taken.push(Taken::Call {
                        id,
                        identity,
                        images,
                    });
                }
                Frame::Settled(ids) => {
                    staged.frame(&mut |out| {
                        Written::Settled(Cow::Borrowed(ids)).payload(out);
                    });
                    staged.taken.push(Taken::Settled(ids));
                }
                Frame::Bound { identity, pairs } => {
                    staged.frame(&mut |out| {
                        Written::Bound {
                            identity: Cow::Borrowed(identity),
                            pairs: Cow::Borrowed(pairs),
                        }
                        .payload(out);
                    });
                    staged.taken.push(Taken::Bound(identity, pairs));
                }
            }
        }
        Ok(staged)
    }

    /// The images of a call of `identity`'s partition, each written row's with the base it
    /// stands on: its newest base this append stages (`staged.fresh`), else the one `placing`
    /// finds, else its own value, staged first as its base.
    fn shown<'f>(
        &self,
        identity: &'f str,
        images: &'f [Image],
        staged: &mut Staged<'f>,
        placing: &mut dyn Placing,
    ) -> Result<Vec<Shown<'f>>, StorageError> {
        let mut shown = Vec::with_capacity(images.len());
        for image in images {
            let (table, row_id, whole, creation_time) = match image {
                Image::Deleted { table, row_id } => {
                    shown.push(Shown::Deleted { table, row_id });
                    continue;
                }
                Image::Value {
                    table,
                    row_id,
                    value: Value::Object(whole),
                    creation_time,
                    ..
                } => (table, row_id, whole, *creation_time),
                Image::Value { .. } => {
                    return Err(StorageError::Invariant(
                        "an image's value is not an object".to_owned(),
                    ));
                }
            };
            let row = (identity.to_owned(), table.clone(), row_id.clone());
            let base = if let Some(&base) = staged.fresh.get(&row) {
                Against::Value(base)
            } else if let Some(fields) = self.based(placing.placed(&row)?) {
                Against::Digests(fields)
            } else {
                staged.frame(&mut |out| base_payload(identity, table, row_id, whole, out));
                staged.taken.push(Taken::Base(row.clone(), whole));
                staged.fresh.insert(row, whole);
                Against::Value(whole)
            };
            shown.push(Shown::Written {
                table,
                row_id,
                creation_time,
                base,
                whole,
            });
        }
        Ok(shown)
    }

    /// docs/spec/storage/outbox.md, Placed
    fn based(&self, placed: Option<Placed>) -> Option<Vec<(String, value::Digest)>> {
        placed
            .filter(|placed| {
                placed.epoch == self.epoch
                    && self.placed == self.epoch
                    && placed.at.saturating_add(placed.length) <= self.end
                    && placed.length > FRAME as u64
            })
            .map(|placed| placed.fields)
    }

    fn look(&mut self) -> Result<(), StorageError> {
        let mut index = Index::scanning();
        if self.end > 0 {
            let file = Arc::clone(&self.files[self.current]);
            let mut reader = Reader::new(file, FRAMES as u64, self.end);
            while reader.at() < self.end {
                let Some((at, frame)) = reader.frame()? else {
                    return Err(unreadable("a frame does not read back"));
                };
                let length = frame.len() as u64;
                index.take(Written::decode(&frame[FRAME..])?, at, length)?;
            }
        }
        self.index.rows = index.rows;
        self.index.live = index.live;
        self.index.dead = index.dead;
        self.index.calls = index.calls;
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
        self.epoch += 1;
        let header = Header {
            epoch: self.epoch,
            region: 0,
            sum: checksum(&[]),
        };
        let head = header.encode();
        let mut bytes = vec![0; FRAMES + RESERVE];
        bytes[..HEADER].copy_from_slice(&head);
        bytes[COPY..FRAMES].copy_from_slice(&head);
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
    /// which then is the current one. The file left keeps everything it held, for a power cut
    /// before the next sync to fall back to.
    fn compact(&mut self) -> Result<(), StorageError> {
        let kept = self
            .naming
            .clone()
            .unwrap_or_else(|| self.index.kept.clone());
        let kept = self.rebind(&kept)?.unwrap_or(kept);
        let (kept, moved) = self.reclaim(kept);
        let other = 1 - self.current;
        let file = Arc::clone(&self.files[other]);
        let laid = self.lay(file.as_ref(), &kept);
        let (index, region) = match laid {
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
        self.epoch += 1;
        self.end = FRAMES as u64 + region;
        self.held = self.end + RESERVE as u64;
        if let Some(from) = moved {
            self.retiring[from] = true;
        }
        self.named();
        self.written = true;
        self.durable = false;
        Ok(())
    }

    fn lay(&self, file: &dyn lsm::File, kept: &Kept) -> Result<(Index, u64), StorageError> {
        let held = self
            .index
            .rows
            .as_ref()
            .ok_or_else(|| unreadable("a compaction without its rows"))?;
        file.truncate(0).map_err(io)?;
        let mut writer = Writer::new(file, FRAMES as u64, true);
        let mut index = Index::scanning();
        let mut rows = Laying::new(held.bases.len());
        for call in held.calls.iter().flatten() {
            for &base in &call.bases {
                let row = rows.row(base, held, &self.index.bound);
                if rows.newest[row] != Some(base) {
                    rows.newest[row] = Some(base);
                    let frame = self.base_frame(&held.bases[base])?;
                    let (at, length) = writer.written(&frame)?;
                    index.take(frame, at, length)?;
                }
            }
            self.call_frame(call, &mut |frame| {
                let (at, length) = writer.written(&frame)?;
                index.take(frame, at, length)
            })?;
        }
        if kept.runs.is_empty() {
            index.kept.file = kept.file;
        } else {
            let frame = Written::Kept(Cow::Borrowed(kept));
            let (at, length) = writer.written(&frame)?;
            index.take(frame, at, length)?;
        }
        writer.flush()?;
        let region = writer.end() - FRAMES as u64;
        let header = Header {
            epoch: self.epoch + 1,
            region,
            sum: writer.sum.as_ref().map_or_default(lsm::Running::finish),
        };
        zero(file, writer.end(), RESERVE as u64).map_err(io)?;
        header.write(file).map_err(io)?;
        Ok((index, region))
    }

    /// The frame lying at `at`, `length` bytes long, in the current file.
    fn read_at(&self, at: u64, length: u64) -> Result<Vec<u8>, StorageError> {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        let mut bytes = vec![0; length];
        let read = self.files[self.current].read(at, &mut bytes).map_err(io)?;
        if read != length {
            return Err(unreadable("a frame is cut short"));
        }
        Ok(bytes)
    }

    fn base_value(&self, base: &Base) -> Result<Object, StorageError> {
        let bytes = self.read_at(base.at, base.length)?;
        match Written::decode(bytes.get(FRAME..).unwrap_or_default())? {
            Written::Base { value, .. } => Ok(value),
            _ => Err(unreadable("a base's frame holds another kind")),
        }
    }

    /// The base frame `base` is, its row and value read through every rename.
    fn base_frame(&self, base: &Base) -> Result<Written<'static>, StorageError> {
        let mut value = self.base_value(base)?;
        let (identity, table, row) = &base.row;
        if !self.index.bound.is_empty() {
            for field in value.values_mut() {
                rename(field, &self.index.bound);
            }
        }
        Ok(Written::Base {
            identity: Cow::Owned(identity.clone()),
            table: Cow::Owned(table.clone()),
            row: Cow::Owned(resolve(&self.index.bound, row).to_owned()),
            value,
        })
    }

    fn call_frame(
        &self,
        call: &Call,
        work: &mut dyn FnMut(Written<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let bytes = self.read_at(call.at, call.length)?;
        let Written::Call {
            id,
            identity,
            path,
            args,
            inserts,
            images,
            receipt,
        } = Written::decode(bytes.get(FRAME..).unwrap_or_default())?
        else {
            return Err(unreadable("a call's frame holds another kind"));
        };
        let bound = &self.index.bound;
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
    /// region written again at the end of its kept file, read through them; `None` when no
    /// partition holds any (docs/spec/storage/outbox.md, Renames).
    fn rebind(&mut self, kept: &Kept) -> Result<Option<Kept>, StorageError> {
        let bound = &self.index.bound;
        let mut renamed: Vec<&str> = kept
            .runs
            .iter()
            .filter(|run| self.index.renamed.contains(&run.identity))
            .map(|run| run.identity.as_str())
            .collect();
        if bound.is_empty() || renamed.is_empty() {
            return Ok(None);
        }
        renamed.sort_unstable();
        renamed.dedup();
        let source = Arc::clone(&self.shelves[kept.file]);
        let mut writer = Writer::new(source.as_ref(), self.filled[kept.file], false);
        let mut runs: Vec<Run> = kept
            .runs
            .iter()
            .filter(|run| !self.index.renamed.contains(&run.identity))
            .cloned()
            .collect();
        for identity in renamed {
            let mut items = Items::new(
                Arc::clone(&source),
                kept.runs
                    .iter()
                    .filter(|run| run.identity == identity)
                    .map(|run| (run.at, run.length))
                    .collect(),
                identity,
            );
            let from = writer.end();
            while let Some(keep) = items.next()? {
                match keep {
                    Keep::Row {
                        table,
                        id,
                        mut value,
                    } => {
                        rename(&mut value, bound);
                        writer.plain(&mut |out| {
                            row_payload(identity, &table, &id, out, &mut |out| {
                                json::write(&value, out);
                            });
                        })?;
                    }
                    Keep::File { .. } => {
                        let (at, length) = items.done()?;
                        runs.push(Run {
                            identity: identity.to_owned(),
                            at,
                            length,
                        });
                    }
                }
            }
            runs.extend(items.damaged.iter().map(|&(at, length)| Run {
                identity: identity.to_owned(),
                at,
                length,
            }));
            if writer.end() > from {
                runs.push(Run {
                    identity: identity.to_owned(),
                    at: from,
                    length: writer.end() - from,
                });
            }
        }
        writer.flush()?;
        source.order().map_err(io)?;
        let end = writer.end();
        self.filled[kept.file] = end;
        coalesce(&mut runs);
        Ok(Some(Kept {
            file: kept.file,
            runs,
        }))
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
        (!runs.is_empty()).then(|| Items::new(Arc::clone(&self.shelves[kept.file]), runs, identity))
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
        self.keeping.clear();
        self.unkept = None;
        if self.naming.is_some() {
            self.append(&[], &mut Unplaced)?;
        }
        self.tidy()?;
        if self.index.kept.runs.is_empty() {
            self.retired = [true, true];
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
        let mut writer = Writer::new(self.shelves[file].as_ref(), self.filled[file], false);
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
    /// the chunks `chunks` appends to a buffer of [`FRAME`] bytes, one at a time, until it answers
    /// false: a chunk held at once, never the file.
    pub(crate) fn keep_file(
        &mut self,
        identity: &str,
        file: &Filed<'_>,
        chunks: &mut dyn FnMut(&mut Vec<u8>) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let into = self.index.kept.file;
        let mut writer = Writer::new(self.shelves[into].as_ref(), self.filled[into], false);
        let (from, _) = writer.plain(&mut |out| file.payload(identity, out))?;
        let mut chunk = std::mem::take(&mut writer.pieces.buffer);
        let mut size = 0;
        loop {
            let lead = chunk.len();
            chunk.resize(lead + FRAME, 0);
            let more = chunks(&mut chunk)?;
            if more && chunk.len() > lead + FRAME {
                size += (chunk.len() - lead - FRAME) as u64;
                seal(&mut chunk[lead..])?;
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
        coalesce(&mut kept.runs);
        self.naming = Some(kept);
        if let Err(error) = self.append(&[], &mut Unplaced) {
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
        };
        if kept.runs.is_empty() {
            self.naming = Some(kept);
            self.retiring = [true, true];
            return;
        }
        let (kept, moved) = self.reclaim(kept);
        if let Some(from) = moved {
            self.retiring[from] = true;
        }
        self.naming = Some(kept);
    }

    /// docs/spec/storage/outbox.md, Compact
    fn reclaim(&mut self, kept: Kept) -> (Kept, Option<usize>) {
        let live: u64 = kept.runs.iter().map(|run| run.length).sum();
        let from = kept.file;
        if self.pinned[1 - from]
            || self.filled[from].saturating_sub(live) < live.max(RESERVE as u64)
        {
            return (kept, None);
        }
        if let Ok(moved) = self.move_runs(&kept) {
            (moved, Some(from))
        } else {
            self.retired[1 - from] = true;
            (kept, None)
        }
    }

    fn move_runs(&mut self, kept: &Kept) -> Result<Kept, StorageError> {
        let from = kept.file;
        let to = 1 - from;
        let mut runs = kept.runs.clone();
        runs.sort_unstable_by(|one, two| (&one.identity, one.at).cmp(&(&two.identity, two.at)));
        let (source, target) = (
            Arc::clone(&self.shelves[from]),
            Arc::clone(&self.shelves[to]),
        );
        target.truncate(0).map_err(io)?;
        self.retired[to] = false;
        self.retiring[to] = false;
        self.filled[to] = 0;
        let mut piece = vec![0; PIECE];
        let mut end = 0;
        let mut moved = Vec::with_capacity(runs.len());
        for run in runs {
            let mut done = 0;
            while done < run.length {
                let take = usize::try_from(run.length - done)
                    .unwrap_or(PIECE)
                    .min(PIECE);
                let read = source.read(run.at + done, &mut piece[..take]).map_err(io)?;
                target.write(end + done, &piece[..read]).map_err(io)?;
                done += read as u64;
                if read < take {
                    break;
                }
            }
            extend(&mut moved, &run.identity, end, done);
            end += done;
        }
        target.order().map_err(io)?;
        self.filled[to] = end;
        Ok(Kept {
            file: to,
            runs: moved,
        })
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
        for (file, retired) in self.retired.iter_mut().enumerate() {
            if *retired && self.shelves[file].truncate(0).is_ok() {
                *retired = false;
                self.filled[file] = 0;
            }
        }
        Ok(())
    }

    /// Orders every frame written so far before every later write, for a fence whose sync of the
    /// log follows at once and makes them durable: on Apple a barrier the log's full sync
    /// flushes, rather than a second flush of the device's cache. Answers whether it ordered
    /// anything, which the log's sync then owes.
    pub(crate) fn order(&mut self) -> Result<bool, StorageError> {
        let written = self.written;
        if written {
            self.files[self.current]
                .order()
                .map_err(|_| indeterminate())?;
            self.written = false;
        }
        self.fenced();
        Ok(written)
    }

    fn fenced(&mut self) {
        self.durable = true;
        self.pinned = [false; 2];
        self.pinned[self.index.kept.file] = !self.index.kept.runs.is_empty();
    }

    pub(crate) const fn position(&self) -> (u64, u64) {
        (self.epoch, self.end)
    }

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
        self.call_frame(call, &mut |frame| {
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
            });
            Ok(())
        })?;
        Ok(carried)
    }

    /// The images `images` spells, each written row's rebuilt from the base `call` stands on.
    fn images(&self, rows: &Rows, call: &Call, images: &str) -> Result<Vec<Image>, StorageError> {
        let shape = || unreadable("an image is not [table, row] or [table, row, time, set, unset]");
        let mut bases = call.bases.iter();
        json::array(images)?
            .into_iter()
            .map(|item| {
                let parts = json::array(item.get())?;
                let (table, row_id) = match (parts.first(), parts.get(1)) {
                    (Some(table), Some(row)) => (string(table.get())?, string(row.get())?),
                    _ => return Err(shape()),
                };
                let [_, _, time, set, unset] = parts.as_slice() else {
                    return if parts.len() == 2 {
                        Ok(Image::Deleted { table, row_id })
                    } else {
                        Err(shape())
                    };
                };
                let json::Json::Number(time) = json::read(time.get())? else {
                    return Err(shape());
                };
                let mut whole = self.base_value(&rows.bases[*bases.next().ok_or_else(shape)?])?;
                for field in json::array(unset.get())? {
                    whole.remove(&string(field.get())?);
                }
                let Value::Object(set) = json::value(set.get())? else {
                    return Err(shape());
                };
                for (field, value) in set {
                    whole.insert(field, value);
                }
                let mut value = Value::Object(whole);
                rename(&mut value, &self.index.bound);
                Ok(Image::Value {
                    table,
                    row_id,
                    value,
                    collaborative: Vec::new(),
                    creation_time: time.as_f64().ok_or_else(shape)?,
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
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn refusal(&self) -> StorageError {
        StorageError::Outbox(format!(
            "{} kept items cannot be read; they were preserved",
            self.damaged
        ))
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

fn coalesce(runs: &mut Vec<Run>) {
    runs.sort_unstable_by(|one, two| (&one.identity, one.at).cmp(&(&two.identity, two.at)));
    let mut joined: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs.drain(..) {
        extend(&mut joined, &run.identity, run.at, run.length);
    }
    *runs = joined;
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
struct Staged<'a> {
    text: String,
    starts: Vec<usize>,
    spliced: Vec<(usize, &'a str)>,
    taken: Vec<Taken<'a>>,
    fresh: FxHashMap<Row, &'a Object>,
}

struct Sealed<'a> {
    bytes: Vec<u8>,
    spliced: Vec<(usize, &'a str)>,
    laid: Vec<(u64, u64)>,
    size: u64,
}

impl<'a> Staged<'a> {
    fn frame(&mut self, payload: &mut dyn FnMut(&mut String)) {
        self.starts.push(framed(&mut self.text, payload));
    }

    fn splice(&mut self, args: &'a str) {
        self.spliced.push((self.text.len(), args));
    }

    fn seal(self) -> Result<(Sealed<'a>, Vec<Taken<'a>>), StorageError> {
        let Self {
            text,
            starts,
            spliced,
            taken,
            ..
        } = self;
        let mut bytes = text.into_bytes();
        let mut laid = Vec::with_capacity(starts.len());
        let mut next = spliced.iter().peekable();
        let mut size = 0;
        for (index, &at) in starts.iter().enumerate() {
            let end = starts.get(index + 1).copied().unwrap_or(bytes.len());
            let splice = next.next_if(|(place, _)| *place < end);
            let long = splice.map_or_default(|(_, args)| args.len());
            let frame = &mut bytes[at..end];
            let length = frame.len() - FRAME + long;
            let mut sum = lsm::Running::new();
            match splice {
                Some((place, args)) => {
                    let (head, tail) = frame[FRAME..].split_at(place - at - FRAME);
                    sum.feed(head);
                    sum.feed(args.as_bytes());
                    sum.feed(tail);
                }
                None => sum.feed(&frame[FRAME..]),
            }
            let written = u32::try_from(length).map_err(|_| oversized())?;
            frame[..4].copy_from_slice(&written.to_be_bytes());
            frame[4..FRAME].copy_from_slice(&sum.finish().to_be_bytes());
            laid.push((size, (FRAME + length) as u64));
            size += (FRAME + length) as u64;
        }
        Ok((
            Sealed {
                bytes,
                spliced,
                laid,
                size,
            },
            taken,
        ))
    }
}

/// What an append takes into the index for one frame it wrote.
enum Taken<'a> {
    Base(Row, &'a Object),
    Call {
        id: &'a str,
        identity: &'a str,
        images: &'a [Image],
    },
    Settled(&'a [String]),
    Bound(&'a str, &'a [(String, String)]),
    Kept(&'a Kept),
}

/// One image of a call an append writes, a written row's with the base it stands on.
enum Shown<'a> {
    Deleted {
        table: &'a str,
        row_id: &'a str,
    },
    Written {
        table: &'a str,
        row_id: &'a str,
        creation_time: f64,
        base: Against<'a>,
        whole: &'a Object,
    },
}

/// A written image's base: its value, staged by the same append, or its place's digests.
enum Against<'a> {
    Value(&'a Object),
    Digests(Vec<(String, value::Digest)>),
}

impl Against<'_> {
    fn holds(&self, field: &str, value: &Value) -> bool {
        match self {
            Self::Value(base) => base.get(field) == Some(value),
            Self::Digests(fields) => fields
                .binary_search_by(|(held, _)| held.as_str().cmp(field))
                .is_ok_and(|at| fields[at].1 == digest(value)),
        }
    }

    fn names(&self, each: &mut dyn FnMut(&str)) {
        match self {
            Self::Value(base) => base.keys().for_each(each),
            Self::Digests(fields) => fields.iter().for_each(|(field, _)| each(field)),
        }
    }
}

impl Shown<'_> {
    fn write(&self, out: &mut String) {
        match self {
            Self::Deleted { table, row_id } => {
                out.push('[');
                json::write_text(table, out);
                out.push(',');
                json::write_text(row_id, out);
                out.push(']');
            }
            Self::Written {
                table,
                row_id,
                creation_time,
                base,
                whole,
            } => delta(table, row_id, *creation_time, base, whole, out),
        }
    }
}

/// Writes the image of row `row` of `table`, its value `whole`, as what it changed against
/// `base`: `[table, row, creationTime, set, unset]`.
fn delta(
    table: &str,
    row: &str,
    creation_time: f64,
    base: &Against<'_>,
    whole: &Object,
    out: &mut String,
) {
    out.push('[');
    json::write_text(table, out);
    out.push(',');
    json::write_text(row, out);
    out.push(',');
    json::write(&Value::Float64(creation_time), out);
    out.push_str(",{");
    let mut first = true;
    for (field, value) in whole.iter() {
        if base.holds(field, value) {
            continue;
        }
        if !std::mem::take(&mut first) {
            out.push(',');
        }
        json::write_text(field, out);
        out.push(':');
        json::write(value, out);
    }
    out.push_str("},[");
    let mut first = true;
    base.names(&mut |field| {
        if whole.contains_key(field) {
            return;
        }
        if !std::mem::take(&mut first) {
            out.push(',');
        }
        json::write_text(field, out);
    });
    out.push_str("]]");
}

/// Each row a call's `images` text names, by table and id, and whether it wrote the row rather
/// than deleting it.
fn rows(images: &str) -> Result<Vec<(String, String, bool)>, StorageError> {
    json::array(images)?
        .into_iter()
        .map(|item| {
            let parts = json::array(item.get())?;
            match parts.as_slice() {
                [table, row] => Ok((string(table.get())?, string(row.get())?, false)),
                [table, row, _, _, _] => Ok((string(table.get())?, string(row.get())?, true)),
                _ => Err(unreadable(
                    "an image is not [table, row] or [table, row, time, set, unset]",
                )),
            }
        })
        .collect()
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
    outbox.probe(&[call("d".to_owned())])?;
    if outbox.end != after {
        return Err(unreadable(
            "the probe's later call is not as long as the one lost",
        ));
    }
    drop(outbox);
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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

/// The growth probe: `n` round trips of a replicated write, each a call and then its `settled`,
/// with a host's step after each writing the zeros it calls for. Answers the writes that grew the
/// current file, the truncates, and the times a file was asked its size, over every round trip.
#[cfg(feature = "bench")]
pub fn grown(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "grown", counts)?)?;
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
        outbox.probe(&[Frame::Settled(vec![id])])?;
        outbox.reserve()?;
    }
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok((tally.extends, tally.truncates, tally.sizes))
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
    let mut outbox = Outbox::open(files()?)?;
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
    measure(&mut || Outbox::open(files()?).map(drop))
}

#[cfg(feature = "bench")]
pub fn rebound(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let mut outbox = Outbox::open(counted(&memory, "rebound", counts)?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let outbox = Outbox::open(files()?)?;
    Ok(n as u64 - readable(&outbox).0)
}

/// docs/spec/storage/outbox.md, Kept
#[cfg(feature = "bench")]
pub fn unkept_moved(n: usize) -> Result<u64, StorageError> {
    let memory = lsm::MemoryIo::new();
    let mut outbox = Outbox::open(probed(&memory, "unmoved", &|file| file)?)?;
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
    let mut outbox = Outbox::open(files()?)?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, 1024, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    let file = Arc::clone(&outbox.shelves[outbox.index.kept.file]);
    let mut at = 0;
    for _ in 0..n / 2 {
        let mut head = [0; 4];
        file.read(at, &mut head).map_err(io)?;
        at += FRAME as u64 + u64::from(u32::from_be_bytes(head));
    }
    let bad = if length { at } else { at + FRAME as u64 + 8 };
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
    let outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(files()?)?;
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
    let mut outbox = Outbox::open(counted(&memory, "appended", counts)?)?;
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
    let mut outbox = Outbox::open(probed(&memory, "compacted", &|file| file)?)?;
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
    let mut outbox = Outbox::open(counted(&memory, "typed", counts)?)?;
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
        if self.bits.load(std::sync::atomic::Ordering::Acquire) & (1 << (self.index + 4)) != 0 {
            return Err(lsm::Error::Io {
                file: "outbox".to_owned(),
                detail: Self::failure().to_owned(),
            });
        }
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
    let outbox = Outbox::open(probed(memory, name, &|file| {
        Arc::new(Armed {
            file,
            index: index.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            bits: Arc::clone(&armed),
        })
    })?)?;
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
    let cut = Outbox::open(probed(&memory, "unlaid", &|file| file)?)?;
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
        let cut = Outbox::open(probed(&memory, "pinned", &|file| file)?)?;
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
        Ok(at + FRAME as u64 + u64::from(u32::from_be_bytes(head)))
    };
    let mut second = good;
    for _ in 0..n / 2 {
        second = frame_end(second)?;
    }
    flip(shelf.as_ref(), second + FRAME as u64 + 8, 0x40)?;
    let chunk = frame_end(rotted_file)?;
    flip(shelf.as_ref(), chunk + FRAME as u64 + 8, 0x40)?;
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
        at += FRAME as u64 + u64::from(u32::from_be_bytes(head));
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
        let mut cursor = 0;
        while cursor + FRAME < bytes.len() {
            let word = |at: usize| {
                u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
            };
            let payload = cursor + FRAME;
            let size = word(cursor) as usize;
            let holds = size > 0
                && payload + size <= bytes.len()
                && bytes[payload] == b'{'
                && checksum(&bytes[payload..payload + size]) == word(cursor + 4)
                && Keep::decode(&bytes[payload..payload + size], "probe", true).is_ok();
            if holds {
                found += 1;
                cursor = payload + size;
            } else {
                cursor += 1;
            }
        }
    }
    Ok((reached, found, scanned))
}

#[cfg(feature = "bench")]
pub fn unread_page(n: usize) -> Result<(u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let (mut outbox, arming) = armed(&memory, "unread")?;
    outbox.keep_begin()?;
    outbox.keep_rows("probe", "drafts", &drafts(n, (1 << 20) / n, "minted"))?;
    outbox.keep_end()?;
    outbox.sync()?;
    outbox.probe(&[bound_to("probe", "minted", "hosted")])?;
    arming.store(
        1 << (4 + 2 + outbox.index.kept.file),
        std::sync::atomic::Ordering::Release,
    );
    let (mut at, mut refused) = (0, 0);
    for _ in 0..128 {
        churned(&mut outbox, &mut at, &mut refused);
    }
    arming.store(0, std::sync::atomic::Ordering::Release);
    outbox.sync()?;
    Ok((refused, (n as u64).saturating_sub(readable(&outbox).0)))
}
