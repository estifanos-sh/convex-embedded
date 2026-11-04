//! The outbox: every replicated write the deployment has not answered, as the plain Convex call
//! it was, in a format frozen for good (docs/spec/storage/outbox.md, Frozen). It lives in two
//! files beside the store's pool and never in the engine, so no change to the store's layout, the
//! engine's files, the wire or the pack can make it unreadable: a version that cannot read the
//! store reads its outbox, resets the store and replays each call. Only this module reads or
//! writes the format, and it reads nothing of the store. It is the store's outbox of unsent
//! writes, not the core's queue of answers (`crates/kernel/src/outbox.rs`).
//!
//! A file is a header and then frames. The header names the format's version, the file's epoch
//! and the region of frames a compaction wrote, with that region's checksum; the frames after the
//! region are appends, each with its own checksum, read until the first that does not hold. The
//! current file is the one with the highest epoch whose header and region hold.

use std::borrow::Cow;
use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Object, Value};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;

use crate::error::StorageError;
use crate::json;
use crate::push::Image;

/// The format's version this build writes and reads.
const VERSION: u8 = 4;
const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// Magic, version, three zero bytes, epoch, region length, region checksum, header checksum.
const HEADER: usize = 36;
/// A frame's length and checksum, before its payload.
const FRAME: usize = 8;
/// Bytes of zeros the current file holds past its last frame, so an append grows no file
/// (docs/spec/storage/maintenance.md, Growth): one WebAssembly page, bounding what an open reads
/// past the frames and the dead bytes a compaction waits for.
pub(crate) const RESERVE: usize = 64 * 1024;

/// The names of the two files beside the store at `path`, as every host opens them.
#[must_use]
pub(crate) fn names(path: &str) -> [String; 2] {
    [format!("{path}-outbox-0"), format!("{path}-outbox-1")]
}

/// The checksum the format names: the low 32 bits of XXH64, seed 0. It is the engine's today,
/// and the format keeps it whatever the engine's becomes.
fn checksum(bytes: &[u8]) -> u32 {
    lsm::checksum(bytes)
}

#[cold]
#[inline(never)]
fn unreadable(detail: &str) -> StorageError {
    StorageError::Outbox(format!(
        "the outbox cannot be read: {detail}; it was preserved"
    ))
}

#[cold]
#[inline(never)]
fn io(error: lsm::Error) -> StorageError {
    StorageError::Engine(error)
}

#[cold]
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
    },
    /// Writes the deployment answered, or that left the store unsent: none is replayed again.
    Settled(Vec<String>),
    /// Renames of the ids calls name: a row an answered write inserted, from the device's id to
    /// the hosted id the deployment gave it, or a row a replay inserts, from the id its call
    /// recorded to the one the replay minted. A later call's arguments and inserts are read
    /// through them.
    Bound(Vec<(String, String)>),
    /// docs/spec/storage/outbox.md, Kept
    Kept {
        identity: String,
        table: String,
        id: String,
        value: Object,
    },
    File {
        identity: String,
        id: String,
        content_type: Option<String>,
        source: Option<String>,
        created: i64,
        bytes: Vec<u8>,
    },
    Restored(Vec<(String, String)>),
}

/// The row a base or an image is of: its partition, table and id as the frame names them.
type Row = (String, String, String);

/// One frame as a file holds it.
enum Written<'a> {
    /// A call, its `images` the JSON text of its rows: `[table, id]` for a row it deleted, else
    /// `[table, id, creationTime, set, unset]`, the row's base with the fields `unset` names
    /// removed and those `set` holds set.
    Call {
        id: Cow<'a, str>,
        identity: Cow<'a, str>,
        path: Cow<'a, str>,
        args: Cow<'a, str>,
        inserts: Cow<'a, [(String, String)]>,
        images: String,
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
    Bound(Cow<'a, [(String, String)]>),
    Kept {
        identity: Cow<'a, str>,
        table: Cow<'a, str>,
        row: Cow<'a, str>,
        value: Cow<'a, str>,
    },
    File {
        identity: Cow<'a, str>,
        id: Cow<'a, str>,
        meta: Cow<'a, str>,
        bytes: Cow<'a, str>,
    },
    Restored(Cow<'a, [(String, String)]>),
}

impl Written<'_> {
    fn payload(&self, out: &mut String) {
        match self {
            Self::Call {
                id,
                identity,
                path,
                args,
                inserts,
                images,
            } => call_payload(id, identity, path, args, inserts, out, &mut |out| {
                out.push_str(images);
            }),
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
            Self::Bound(bound) => {
                out.push_str("{\"bound\":");
                pairs(bound, out);
                out.push('}');
            }
            Self::Kept {
                identity,
                table,
                row,
                value,
            } => kept_payload(identity, table, row, value, out),
            Self::File {
                identity,
                id,
                meta,
                bytes,
            } => file_payload(identity, id, meta, bytes, out),
            Self::Restored(restored) => {
                out.push_str("{\"restored\":");
                pairs(restored, out);
                out.push('}');
            }
        }
    }

    fn decode(payload: &[u8]) -> Result<Written<'static>, StorageError> {
        let text = std::str::from_utf8(payload).map_err(|_| unreadable("a frame is not UTF-8"))?;
        let fields = json::object(text).map_err(|_| unreadable("a frame is not a JSON object"))?;
        let field = |name: &str| fields.get(name).map(|raw| raw.get());
        let required = |name: &str| field(name).ok_or_else(|| unreadable("a frame lacks a field"));
        if let Some(id) = field("call") {
            return Ok(Written::Call {
                id: Cow::Owned(string(id)?),
                identity: Cow::Owned(string(required("identity")?)?),
                path: Cow::Owned(string(required("path")?)?),
                args: Cow::Owned(required("args")?.to_owned()),
                inserts: Cow::Owned(pairs_decode(required("inserts")?)?),
                images: required("images")?.to_owned(),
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
            return pairs_decode(bound).map(|pairs| Written::Bound(Cow::Owned(pairs)));
        }
        if let Some(kept) = field("kept") {
            let parts = json::array(kept)?;
            let [table, row, value] = parts.as_slice() else {
                return Err(unreadable("a kept row is not [table, row, value]"));
            };
            return Ok(Written::Kept {
                identity: Cow::Owned(string(required("identity")?)?),
                table: Cow::Owned(string(table.get())?),
                row: Cow::Owned(string(row.get())?),
                value: Cow::Owned(value.get().to_owned()),
            });
        }
        if let Some(id) = field("file") {
            return Ok(Written::File {
                identity: Cow::Owned(string(required("identity")?)?),
                id: Cow::Owned(string(id)?),
                meta: Cow::Owned(required("meta")?.to_owned()),
                bytes: Cow::Owned(required("bytes")?.to_owned()),
            });
        }
        if let Some(restored) = field("restored") {
            return pairs_decode(restored).map(|pairs| Written::Restored(Cow::Owned(pairs)));
        }
        Err(unreadable("a frame of a kind this version does not hold"))
    }
}

/// Appends a frame to `out`, its payload what `payload` writes, and answers where it begins:
/// eight zero bytes stand for its length and checksum until [`sealed`] writes them.
fn framed(out: &mut String, payload: &mut dyn FnMut(&mut String)) -> usize {
    let at = out.len();
    out.push_str("\0\0\0\0\0\0\0\0");
    payload(out);
    at
}

/// `text`'s bytes, each frame [`framed`] began at an offset of `starts` given its payload's
/// length and checksum: the frame there runs to the next start, or to the end.
fn sealed(text: String, starts: &[usize]) -> Vec<u8> {
    let mut bytes = text.into_bytes();
    for (index, &at) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(bytes.len());
        let payload = &bytes[at + FRAME..end];
        let length = u32::try_from(payload.len()).unwrap_or(u32::MAX);
        let sum = checksum(payload);
        bytes[at..at + 4].copy_from_slice(&length.to_be_bytes());
        bytes[at + 4..at + FRAME].copy_from_slice(&sum.to_be_bytes());
    }
    bytes
}

fn call_payload(
    id: &str,
    identity: &str,
    path: &str,
    args: &str,
    inserts: &[(String, String)],
    out: &mut String,
    images: &mut dyn FnMut(&mut String),
) {
    out.push_str("{\"call\":");
    json::write_text(id, out);
    out.push_str(",\"identity\":");
    json::write_text(identity, out);
    out.push_str(",\"path\":");
    json::write_text(path, out);
    out.push_str(",\"args\":");
    out.push_str(args);
    out.push_str(",\"inserts\":");
    pairs(inserts, out);
    out.push_str(",\"images\":");
    images(out);
    out.push('}');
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

fn file_meta(content_type: Option<&str>, source: Option<&str>, created: i64) -> String {
    let mut meta = String::from("[");
    optional(content_type, &mut meta);
    meta.push(',');
    optional(source, &mut meta);
    meta.push(',');
    meta.push_str(&created.to_string());
    meta.push(']');
    meta
}

fn kept_payload(identity: &str, table: &str, row: &str, value: &str, out: &mut String) {
    out.push_str("{\"kept\":[");
    json::write_text(table, out);
    out.push(',');
    json::write_text(row, out);
    out.push(',');
    out.push_str(value);
    out.push_str("],\"identity\":");
    json::write_text(identity, out);
    out.push('}');
}

fn file_payload(identity: &str, id: &str, meta: &str, bytes: &str, out: &mut String) {
    out.push_str("{\"file\":");
    json::write_text(id, out);
    out.push_str(",\"identity\":");
    json::write_text(identity, out);
    out.push_str(",\"meta\":");
    out.push_str(meta);
    out.push_str(",\"bytes\":");
    out.push_str(bytes);
    out.push('}');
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

/// A file's header, as its first [`HEADER`] bytes hold it.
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

    /// The header `bytes` begin with: `None` for a file that holds none (empty, torn, or never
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
        if head[8] != VERSION || head[9..12] != [0, 0, 0] {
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

/// Where a live call's frame lies in the current file, and the base each of its images of a
/// written row stands on, in order.
struct Call {
    id: String,
    identity: String,
    at: u64,
    length: u64,
    bases: Vec<usize>,
}

/// How long a base frame of the current file is, how many live calls stand on it (one no live
/// call stands on is dead), its row, and the plain values it holds, which every later image of
/// the row is written against without reading the file back. What the bases hold in memory is
/// what the file holds of them, which compaction keeps under about twice the live ones.
struct Base {
    length: u64,
    uses: usize,
    row: Row,
    value: Object,
}

struct KeptAt {
    identity: String,
    id: String,
    at: u64,
    length: u64,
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
        bytes: Vec<u8>,
    },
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
}

/// The two files and what the current one holds.
pub(crate) struct Outbox {
    files: [Arc<dyn lsm::File>; 2],
    current: usize,
    epoch: u64,
    /// Where the next frame goes in the current file.
    end: u64,
    /// The bytes the current file holds: its frames, then zeros.
    held: u64,
    /// The calls of the current file in file order, `None` once settled.
    calls: Vec<Option<Call>>,
    at: FxHashMap<String, usize>,
    /// The base frames of the current file in file order, and the newest of each row: the one
    /// a call written after it stands on.
    bases: Vec<Base>,
    newest: FxHashMap<Row, usize>,
    bound: FxHashMap<String, String>,
    kept: Vec<Option<KeptAt>>,
    kept_at: FxHashMap<(String, String), usize>,
    naming: Vec<(String, String)>,
    /// Bytes of the live calls' frames and the bases they stand on, and of everything else past
    /// the header.
    live: u64,
    dead: u64,
    /// Whether frames were written since the last sync, and whether the current file has been
    /// synced since it became current: until then the other file is what a power cut falls back
    /// to, so no compaction may overwrite it.
    written: bool,
    durable: bool,
}

impl Outbox {
    /// Reads the outbox `files` hold: the current file's live calls and bindings.
    pub(crate) fn open(files: [Arc<dyn lsm::File>; 2]) -> Result<Self, StorageError> {
        let mut headers = Vec::with_capacity(2);
        for (index, file) in files.iter().enumerate() {
            let mut head = [0; HEADER];
            let read = file.read(0, &mut head).map_err(io)?;
            if let Some(header) = Header::decode(&head[..read])? {
                headers.push((index, header));
            }
        }
        headers.sort_unstable_by_key(|(_, header)| std::cmp::Reverse(header.epoch));
        let mut best: Option<(usize, Header, Vec<u8>)> = None;
        for (index, header) in headers {
            let bytes = whole(files[index].as_ref())?;
            let region = usize::try_from(header.region).unwrap_or(usize::MAX);
            let held = bytes
                .get(HEADER..HEADER.saturating_add(region))
                .is_some_and(|region| checksum(region) == header.sum);
            if held {
                best = Some((index, header, bytes));
                break;
            }
        }
        let mut outbox = Self {
            files,
            current: 0,
            epoch: 0,
            end: 0,
            held: 0,
            calls: Vec::new(),
            at: FxHashMap::default(),
            bases: Vec::new(),
            newest: FxHashMap::default(),
            bound: FxHashMap::default(),
            kept: Vec::new(),
            kept_at: FxHashMap::default(),
            naming: Vec::new(),
            live: 0,
            dead: 0,
            written: false,
            durable: false,
        };
        if let Some((index, header, bytes)) = best {
            outbox.current = index;
            outbox.epoch = header.epoch;
            outbox.end = outbox.scan(&bytes)?;
            outbox.held = bytes.len() as u64;
            outbox.cut(&bytes)?;
            // Frames an earlier run wrote may sit in the page cache alone, so the first fence
            // syncs them.
            outbox.written = outbox.end > HEADER as u64;
        }
        Ok(outbox)
    }

    /// Zeroes what the current file holds past its last frame, ordered before any later write,
    /// so an append never lands in front of a stale frame that would read as its successor
    /// (docs/spec/storage/outbox.md, Cut).
    fn cut(&self, bytes: &[u8]) -> Result<(), StorageError> {
        let from = usize::try_from(self.end).unwrap_or(usize::MAX);
        let Some(last) = bytes
            .get(from..)
            .and_then(|tail| tail.iter().rposition(|&byte| byte != 0))
        else {
            return Ok(());
        };
        let file = &self.files[self.current];
        file.write(self.end, &vec![0; last + 1]).map_err(io)?;
        file.order().map_err(io)
    }

    /// Reads every frame past the header, answering where the first that does not hold begins.
    fn scan(&mut self, bytes: &[u8]) -> Result<u64, StorageError> {
        let mut at = HEADER;
        while let Some(head) = bytes.get(at..at + FRAME) {
            let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let sum = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
            let Some(payload) = bytes.get(at + FRAME..at + FRAME + length) else {
                break;
            };
            if length == 0 || checksum(payload) != sum {
                break;
            }
            self.take(
                Written::decode(payload)?,
                at as u64,
                (FRAME + length) as u64,
            )?;
            at += FRAME + length;
        }
        Ok(at as u64)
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
                value,
            } => {
                self.take_base(
                    (identity.into_owned(), table.into_owned(), row.into_owned()),
                    value,
                    length,
                );
                Ok(())
            }
            Written::Settled(ids) => {
                self.take_settled(&ids, length);
                Ok(())
            }
            Written::Bound(pairs) => {
                self.dead += length;
                self.bound.extend(
                    pairs
                        .iter()
                        .map(|(local, hosted)| (local.clone(), hosted.clone())),
                );
                Ok(())
            }
            Written::Kept { identity, row, .. } => {
                self.take_kept(&identity, &row, at, length);
                Ok(())
            }
            Written::File { identity, id, .. } => {
                self.take_kept(&identity, &id, at, length);
                Ok(())
            }
            Written::Restored(pairs) => {
                self.take_restored(&pairs, length);
                Ok(())
            }
        }
    }

    /// docs/spec/storage/outbox.md, Live
    fn take_kept(&mut self, identity: &str, id: &str, at: u64, length: u64) {
        let key = (identity.to_owned(), id.to_owned());
        if let Some(older) = self
            .kept_at
            .insert(key, self.kept.len())
            .and_then(|index| self.kept[index].take())
        {
            self.live -= older.length;
            self.dead += older.length;
        }
        self.live += length;
        self.kept.push(Some(KeptAt {
            identity: identity.to_owned(),
            id: id.to_owned(),
            at,
            length,
        }));
    }

    fn take_restored(&mut self, pairs: &[(String, String)], length: u64) {
        self.dead += length;
        for (identity, id) in pairs {
            let Some(kept) = self
                .kept_at
                .remove(&(identity.clone(), id.clone()))
                .and_then(|index| self.kept[index].take())
            else {
                continue;
            };
            self.live -= kept.length;
            self.dead += kept.length;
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
        // A call appended again stands where it first stood; its later frame is dead.
        if self.at.contains_key(id) {
            self.dead += length;
            return Ok(());
        }
        let mut bases = Vec::new();
        for (table, row, written) in rows {
            if !written {
                continue;
            }
            let base = *self
                .newest
                .get(&(identity.to_owned(), table.to_owned(), row.to_owned()))
                .ok_or_else(|| unreadable("an image stands on no base"))?;
            let held = &mut self.bases[base];
            held.uses += 1;
            if held.uses == 1 {
                self.dead -= held.length;
                self.live += held.length;
            }
            bases.push(base);
        }
        self.live += length;
        self.at.insert(id.to_owned(), self.calls.len());
        self.calls.push(Some(Call {
            id: id.to_owned(),
            identity: identity.to_owned(),
            at,
            length,
            bases,
        }));
        Ok(())
    }

    fn take_base(&mut self, row: Row, value: Object, length: u64) {
        self.dead += length;
        self.newest.insert(row.clone(), self.bases.len());
        self.bases.push(Base {
            length,
            uses: 0,
            row,
            value,
        });
    }

    fn take_settled(&mut self, ids: &[String], length: u64) {
        self.dead += length;
        for id in ids {
            let Some(call) = self
                .at
                .remove(id)
                .and_then(|index| self.calls[index].take())
            else {
                continue;
            };
            self.live -= call.length;
            self.dead += call.length;
            for base in call.bases {
                let held = &mut self.bases[base];
                held.uses -= 1;
                if held.uses == 0 {
                    self.live -= held.length;
                    self.dead += held.length;
                }
            }
        }
    }

    /// Appends `frames` in one write at the current file's end, after compacting the file once its
    /// dead bytes weigh as much as its live ones and a sync has made it the one a power cut keeps,
    /// and answers where they begin. A call's image of a row with no base in its partition writes
    /// the row's base first; every other is written as what it changed against its row's newest
    /// base, which the index holds, so an append reads nothing back. The write is its last step
    /// that can fail, so a failed append takes nothing into the index (docs/spec/storage/outbox.md,
    /// Withdrawn).
    pub(crate) fn append(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        if frames.is_empty() && self.naming.is_empty() {
            return Ok(self.end);
        }
        if self.end == 0 {
            self.start()?;
        } else if self.dead >= self.live.max(RESERVE as u64) {
            if self.live > 0 && !self.durable {
                self.sync()?;
            }
            self.compact()?;
        }
        let naming = (!self.naming.is_empty()).then(|| Frame::Restored(self.naming.clone()));
        let staged = self.stage(naming.iter().chain(frames), frames.len() + 1)?;
        let Staged {
            text,
            starts,
            taken,
            ..
        } = staged;
        let ends = starts.iter().skip(1).copied().chain([text.len()]);
        if starts
            .iter()
            .zip(ends)
            .any(|(from, to)| u32::try_from(to - from - FRAME).is_err())
        {
            return Err(StorageError::Outbox(
                "a frame is past the 4 GiB a frame's length holds".to_owned(),
            ));
        }
        let bytes = sealed(text, &starts);
        if let Err(error) = self.files[self.current].write(self.end, &bytes) {
            return Err(self.withdraw(self.end + bytes.len() as u64, error));
        }
        self.written = true;
        let base = self.end;
        for (index, taken) in taken.into_iter().enumerate() {
            let from = starts[index];
            let length = (starts.get(index + 1).copied().unwrap_or(bytes.len()) - from) as u64;
            self.taken(taken, base + from as u64, length)?;
        }
        self.end = base + bytes.len() as u64;
        self.held = self.held.max(self.end);
        if naming.is_some() {
            self.naming.clear();
        }
        Ok(base)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn name(&mut self, pairs: Vec<(String, String)>) {
        self.naming.extend(pairs);
    }

    pub(crate) const fn naming(&self) -> usize {
        self.naming.len()
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(crate) fn tidy(&mut self) -> Result<(), StorageError> {
        if self.end == 0 || self.dead < self.live.max(RESERVE as u64) {
            return Ok(());
        }
        if self.live > 0 && !self.durable {
            self.sync()?;
        }
        self.compact()
    }

    /// Cuts what a failed write meant to lay from the current file's end to `to`
    /// (docs/spec/storage/outbox.md, Withdrawn): answers `error`, or an indeterminate outcome.
    #[cold]
    #[inline(never)]
    fn withdraw(&mut self, to: u64, error: lsm::Error) -> StorageError {
        let zeros = usize::try_from(to.min(self.held).saturating_sub(self.end)).unwrap_or(0);
        let file = &self.files[self.current];
        let cut = file
            .truncate(self.held)
            .and_then(|()| file.write(self.end, &vec![0; zeros]))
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
        let zeros = usize::try_from(self.end.saturating_sub(from)).unwrap_or(0);
        let file = &self.files[self.current];
        file.write(from, &vec![0; zeros])
            .and_then(|()| file.sync())
            .map_err(|_| indeterminate())
    }

    /// Takes a frame an append wrote at `at` into the index.
    fn taken(&mut self, taken: Taken<'_>, at: u64, length: u64) -> Result<(), StorageError> {
        match taken {
            Taken::Base(row, value) => {
                self.take_base(row, value.clone(), length);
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
            Taken::Bound(pairs) => self.take(Written::Bound(Cow::Borrowed(pairs)), at, length),
            Taken::Kept { identity, id } => {
                self.take_kept(identity, id, at, length);
                Ok(())
            }
            Taken::Restored(pairs) => {
                self.take_restored(pairs, length);
                Ok(())
            }
        }
    }

    fn stage<'f>(
        &self,
        frames: impl Iterator<Item = &'f Frame>,
        count: usize,
    ) -> Result<Staged<'f>, StorageError> {
        let mut staged = Staged {
            text: String::new(),
            starts: Vec::with_capacity(count),
            taken: Vec::with_capacity(count),
            fresh: FxHashMap::default(),
        };
        for frame in frames {
            match frame {
                Frame::Call {
                    id,
                    identity,
                    path,
                    args,
                    inserts,
                    images,
                } => {
                    let shown = self.shown(identity, images, &mut staged)?;
                    staged.frame(&mut |out| {
                        call_payload(id, identity, path, args, inserts, out, &mut |out| {
                            out.push('[');
                            for (index, image) in shown.iter().enumerate() {
                                if index > 0 {
                                    out.push(',');
                                }
                                image.write(out);
                            }
                            out.push(']');
                        });
                    });
                    staged.taken.push(Taken::Call {
                        id,
                        identity,
                        images,
                    });
                }
                Frame::Settled(ids) => {
                    staged.frame(&mut |out| Written::Settled(Cow::Borrowed(ids)).payload(out));
                    staged.taken.push(Taken::Settled(ids));
                }
                Frame::Bound(pairs) => {
                    staged.frame(&mut |out| Written::Bound(Cow::Borrowed(pairs)).payload(out));
                    staged.taken.push(Taken::Bound(pairs));
                }
                Frame::Kept {
                    identity,
                    table,
                    id,
                    value,
                } => {
                    let mut text = String::new();
                    json::write_object(value, &mut text);
                    staged.frame(&mut |out| kept_payload(identity, table, id, &text, out));
                    staged.taken.push(Taken::Kept { identity, id });
                }
                Frame::File {
                    identity,
                    id,
                    content_type,
                    source,
                    created,
                    bytes,
                } => {
                    let meta = file_meta(content_type.as_deref(), source.as_deref(), *created);
                    let encoded = format!("\"{}\"", BASE64.encode(bytes));
                    staged.frame(&mut |out| file_payload(identity, id, &meta, &encoded, out));
                    staged.taken.push(Taken::Kept { identity, id });
                }
                Frame::Restored(pairs) => {
                    staged.frame(&mut |out| Written::Restored(Cow::Borrowed(pairs)).payload(out));
                    staged.taken.push(Taken::Restored(pairs));
                }
            }
        }
        Ok(staged)
    }

    /// The images of a call of `identity`'s partition, each written row's with the base it
    /// stands on: its newest base this append stages (`staged.fresh`), else the newest the index
    /// holds, else its own value, staged first as its base.
    fn shown<'s, 'f: 's>(
        &'s self,
        identity: &'f str,
        images: &'f [Image],
        staged: &mut Staged<'f>,
    ) -> Result<Vec<Shown<'s>>, StorageError> {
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
                base
            } else if let Some(&base) = self.newest.get(&row) {
                &self.bases[base].value
            } else {
                staged.frame(&mut |out| base_payload(identity, table, row_id, whole, out));
                staged.taken.push(Taken::Base(row.clone(), whole));
                staged.fresh.insert(row, whole);
                whole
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

    /// Makes the current file hold a header of the next epoch and nothing else.
    fn start(&mut self) -> Result<(), StorageError> {
        self.epoch += 1;
        let header = Header {
            epoch: self.epoch,
            region: 0,
            sum: checksum(&[]),
        };
        let mut bytes = header.encode().to_vec();
        bytes.resize(HEADER + RESERVE, 0);
        let file = &self.files[self.current];
        file.truncate(0).map_err(io)?;
        file.write(0, &bytes).map_err(io)?;
        self.end = HEADER as u64;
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

    /// Writes the live calls, each after the bases it stands on and every binding applied, as
    /// the region of the other file under the next epoch, which then is the current one. The
    /// file left keeps everything it held, for a power cut before the next sync to fall back to.
    fn compact(&mut self) -> Result<(), StorageError> {
        let mut frames = Vec::new();
        let mut kept = vec![false; self.bases.len()];
        for call in self.calls.iter().flatten() {
            for &base in &call.bases {
                if !std::mem::replace(&mut kept[base], true) {
                    frames.push(self.base_frame(base));
                }
            }
            frames.push(self.frame(call)?);
        }
        for kept in self.kept.iter().flatten() {
            frames.push(self.kept_frame(kept)?);
        }
        let mut text = String::new();
        let starts: Vec<usize> = frames
            .iter()
            .map(|frame| framed(&mut text, &mut |out| frame.payload(out)))
            .collect();
        let mut region = sealed(text, &starts);
        let length = region.len();
        let other = 1 - self.current;
        let header = Header {
            epoch: self.epoch + 1,
            region: length as u64,
            sum: checksum(&region),
        };
        region.resize(length + RESERVE, 0);
        let file = &self.files[other];
        let written = file
            .truncate(0)
            .and_then(|()| file.write(HEADER as u64, &region))
            .and_then(|()| file.write(0, &header.encode()));
        if let Err(error) = written {
            return Err(match file.truncate(0).and_then(|()| file.sync()) {
                Ok(()) => io(error),
                Err(_) => indeterminate(),
            });
        }
        self.current = other;
        self.epoch += 1;
        self.end = (HEADER + length) as u64;
        self.held = (HEADER + region.len()) as u64;
        self.calls.clear();
        self.at.clear();
        self.bases.clear();
        self.newest.clear();
        self.bound.clear();
        self.kept.clear();
        self.kept_at.clear();
        self.live = 0;
        self.dead = 0;
        for (index, frame) in frames.into_iter().enumerate() {
            let from = starts[index];
            let to = starts.get(index + 1).copied().unwrap_or(length);
            self.take(frame, (HEADER + from) as u64, (to - from) as u64)?;
        }
        self.written = true;
        self.durable = false;
        Ok(())
    }

    /// The frame lying at `at`, `length` bytes long, in the current file.
    fn read_at(&self, at: u64, length: u64) -> Result<Written<'static>, StorageError> {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        let mut bytes = vec![0; length];
        let read = self.files[self.current].read(at, &mut bytes).map_err(io)?;
        if read != length {
            return Err(unreadable("a frame is cut short"));
        }
        Written::decode(bytes.get(FRAME..).unwrap_or_default())
    }

    /// The base frame `base` is, its row and value read through every rename.
    fn base_frame(&self, base: usize) -> Written<'static> {
        let Base {
            row: (identity, table, row),
            value,
            ..
        } = &self.bases[base];
        let mut value = value.clone();
        if !self.bound.is_empty() {
            for field in value.values_mut() {
                rename(field, &self.bound);
            }
        }
        Written::Base {
            identity: Cow::Owned(identity.clone()),
            table: Cow::Owned(table.clone()),
            row: Cow::Owned(resolve(&self.bound, row).to_owned()),
            value,
        }
    }

    /// The call frame `call` is, its arguments, inserts and images read through every rename.
    fn frame(&self, call: &Call) -> Result<Written<'static>, StorageError> {
        let Written::Call {
            id,
            identity,
            path,
            args,
            inserts,
            images,
        } = self.read_at(call.at, call.length)?
        else {
            return Err(unreadable("a call's frame holds another kind"));
        };
        if self.bound.is_empty() {
            return Ok(Written::Call {
                id,
                identity,
                path,
                args,
                inserts,
                images,
            });
        }
        let mut value = json::value(&args)?;
        rename(&mut value, &self.bound);
        let mut args = String::new();
        json::write(&value, &mut args);
        Ok(Written::Call {
            id,
            identity,
            path,
            args: Cow::Owned(args),
            inserts: inserts
                .iter()
                .map(|(table, row)| (table.clone(), resolve(&self.bound, row).to_owned()))
                .collect(),
            images: renamed(&images, &self.bound)?,
        })
    }

    fn kept_frame(&self, kept: &KeptAt) -> Result<Written<'static>, StorageError> {
        match self.read_at(kept.at, kept.length)? {
            Written::Kept {
                identity,
                table,
                row,
                value,
            } if !self.bound.is_empty() => {
                let mut value = json::value(&value)?;
                rename(&mut value, &self.bound);
                let mut text = String::new();
                json::write(&value, &mut text);
                Ok(Written::Kept {
                    identity,
                    table,
                    row,
                    value: Cow::Owned(text),
                })
            }
            frame @ (Written::Kept { .. } | Written::File { .. }) => Ok(frame),
            _ => Err(unreadable("a kept frame holds another kind")),
        }
    }

    pub(crate) fn kept(&self, identity: &str) -> Vec<String> {
        self.kept
            .iter()
            .flatten()
            .filter(|kept| kept.identity == identity)
            .map(|kept| kept.id.clone())
            .collect()
    }

    pub(crate) fn keep_read(&self, identity: &str, id: &str) -> Result<Option<Keep>, StorageError> {
        let Some(kept) = self
            .kept_at
            .get(&(identity.to_owned(), id.to_owned()))
            .and_then(|&index| self.kept[index].as_ref())
        else {
            return Ok(None);
        };
        let shape = || unreadable("a kept file's meta is not [type, source, created]");
        match self.kept_frame(kept)? {
            Written::Kept {
                table, row, value, ..
            } => {
                let mut value = json::value(&value)?;
                rename(&mut value, &self.bound);
                Ok(Some(Keep::Row {
                    table: table.into_owned(),
                    id: row.into_owned(),
                    value,
                }))
            }
            Written::File {
                id, meta, bytes, ..
            } => {
                let parts = json::array(&meta)?;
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
                let created = created.as_i64().ok_or_else(shape)?;
                let bytes = BASE64
                    .decode(string(&bytes)?)
                    .map_err(|_| unreadable("a kept file's bytes are not base64"))?;
                Ok(Some(Keep::File {
                    id: id.into_owned(),
                    content_type: text(content_type)?,
                    source: text(source)?,
                    created,
                    bytes,
                }))
            }
            _ => Err(unreadable("a kept frame holds another kind")),
        }
    }

    /// Makes every frame written so far durable.
    pub(crate) fn sync(&mut self) -> Result<(), StorageError> {
        if self.written {
            self.files[self.current]
                .sync()
                .map_err(|_| indeterminate())?;
            self.written = false;
        }
        self.durable = true;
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
        self.durable = true;
        Ok(written)
    }

    pub(crate) const fn position(&self) -> (u64, u64) {
        (self.epoch, self.end)
    }

    pub(crate) fn calls(&self) -> Vec<(String, String)> {
        self.calls
            .iter()
            .flatten()
            .map(|call| (call.id.clone(), call.identity.clone()))
            .collect()
    }

    /// Whether the outbox holds `id` live.
    pub(crate) fn holds(&self, id: &str) -> bool {
        self.at.contains_key(id)
    }

    /// The live calls of `identity`'s partition, in the order they were written.
    pub(crate) fn ids(&self, identity: &str) -> Vec<String> {
        self.calls
            .iter()
            .flatten()
            .filter(|call| call.identity == identity)
            .map(|call| call.id.clone())
            .collect()
    }

    /// The live call `id`, read whole, its arguments and images read through every binding and
    /// each image rebuilt from its row's base.
    pub(crate) fn read(&self, id: &str) -> Result<Option<Carried>, StorageError> {
        let Some(call) = self
            .at
            .get(id)
            .and_then(|&index| self.calls[index].as_ref())
        else {
            return Ok(None);
        };
        let Written::Call {
            id,
            path,
            args,
            inserts,
            images,
            ..
        } = self.frame(call)?
        else {
            return Err(unreadable("a call's frame holds another kind"));
        };
        let shape = || unreadable("an image is not [table, row] or [table, row, time, set, unset]");
        let mut bases = call.bases.iter();
        let images = json::array(&images)?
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
                let mut whole = self.bases[*bases.next().ok_or_else(shape)?].value.clone();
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
                rename(&mut value, &self.bound);
                Ok(Image::Value {
                    table,
                    row_id,
                    value,
                    collaborative: Vec::new(),
                    creation_time: time.as_f64().ok_or_else(shape)?,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Some(Carried {
            id: id.into_owned(),
            path: path.into_owned(),
            args: json::value(&args)?,
            inserts: inserts.into_owned(),
            images,
        }))
    }
}

/// The frames an append writes, as text: where each begins, what each takes into the index
/// once written, and the bases it writes, by row.
struct Staged<'a> {
    text: String,
    starts: Vec<usize>,
    taken: Vec<Taken<'a>>,
    fresh: FxHashMap<Row, &'a Object>,
}

impl Staged<'_> {
    fn frame(&mut self, payload: &mut dyn FnMut(&mut String)) {
        self.starts.push(framed(&mut self.text, payload));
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
    Bound(&'a [(String, String)]),
    Kept {
        identity: &'a str,
        id: &'a str,
    },
    Restored(&'a [(String, String)]),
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
        base: &'a Object,
        whole: &'a Object,
    },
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
    base: &Object,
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
        if base.get(field) == Some(value) {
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
    for field in base.keys().filter(|field| !whole.contains_key(field)) {
        if !std::mem::take(&mut first) {
            out.push(',');
        }
        json::write_text(field, out);
    }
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

/// Every byte `file` holds.
fn whole(file: &dyn lsm::File) -> Result<Vec<u8>, StorageError> {
    let size = usize::try_from(file.size().map_err(io)?).unwrap_or(usize::MAX);
    let mut bytes = vec![0; size];
    let read = file.read(0, &mut bytes).map_err(io)?;
    bytes.truncate(read);
    Ok(bytes)
}

/// The torn-tail probe (docs/spec/storage/outbox.md, Cut): calls `a` and `b` and then `stale`
/// more are appended, unsynced; a power cut keeps the stale ones and loses `b`, its bytes zeros;
/// an open appends `d`, exactly as long as `b`, over `b`'s place; a second open reads the file.
/// Answers how many of the stale calls that second open reads as live: each one a call the cut
/// lost the frame before, read again after a later write.
#[cfg(feature = "bench")]
pub fn torn(stale: usize) -> Result<usize, StorageError> {
    let memory = lsm::MemoryIo::new();
    let names = names("torn");
    let files = || -> Result<[Arc<dyn lsm::File>; 2], StorageError> {
        Ok([
            lsm::Io::open(&memory, &names[0]).map_err(io)?,
            lsm::Io::open(&memory, &names[1]).map_err(io)?,
        ])
    };
    let call = |id: String| Frame::Call {
        id,
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: "{}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
    };
    let mut outbox = Outbox::open(files()?)?;
    outbox.append(&[call("a".to_owned())])?;
    let lost = outbox.end;
    outbox.append(&[call("b".to_owned())])?;
    let after = outbox.end;
    for at in 0..stale {
        outbox.append(&[call(format!("stale{at}"))])?;
    }
    let file = Arc::clone(&outbox.files[outbox.current]);
    drop(outbox);
    let zeros = vec![0; usize::try_from(after - lost).unwrap_or(0)];
    file.write(lost, &zeros).map_err(io)?;
    let mut outbox = Outbox::open(files()?)?;
    outbox.append(&[call("d".to_owned())])?;
    if outbox.end != after {
        return Err(unreadable(
            "the probe's later call is not as long as the one lost",
        ));
    }
    drop(outbox);
    let outbox = Outbox::open(files()?)?;
    Ok(outbox
        .calls
        .iter()
        .flatten()
        .filter(|call| call.id.starts_with("stale"))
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
    let names = names("refused");
    let full = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let files = || -> Result<[Arc<dyn lsm::File>; 2], StorageError> {
        let file = |name: &str| -> Result<Arc<dyn lsm::File>, StorageError> {
            Ok(Arc::new(Full {
                file: lsm::Io::open(&memory, name).map_err(io)?,
                full: Arc::clone(&full),
            }))
        };
        Ok([file(&names[0])?, file(&names[1])?])
    };
    let call = |id: String| Frame::Call {
        id,
        identity: "probe".to_owned(),
        path: "notes:editTitle".to_owned(),
        args: "{\"title\":\"a title being typed\"}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
    };
    let mut outbox = Outbox::open(files()?)?;
    let mut previous: Option<String> = None;
    let mut at = 0;
    while !grow && outbox.dead + 4096 < outbox.live.max(RESERVE as u64) {
        let id = format!("churn{at:08}");
        let mut frames = vec![call(id.clone())];
        frames.extend(previous.replace(id).map(|id| Frame::Settled(vec![id])));
        outbox.append(&frames)?;
        outbox.reserve()?;
        at += 1;
    }
    if grow {
        outbox.append(&[call("seed".to_owned())])?;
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
        match outbox.append(&frames) {
            Ok(_) => previous = Some(id),
            Err(_) => failed.push(id),
        }
        at += 1;
    }
    let landed = at - filled - failed.len();
    drop(outbox);
    full.store(false, std::sync::atomic::Ordering::Release);
    let outbox = Outbox::open(files()?)?;
    let live = failed.iter().filter(|id| outbox.holds(id)).count();
    Ok((landed, live))
}

/// The growth probe: `n` round trips of a replicated write, each a call and then its `settled`,
/// with a host's step after each writing the zeros it calls for. Answers the writes that grew the
/// current file, the truncates, and the times a file was asked its size, over every round trip.
#[cfg(feature = "bench")]
pub fn grown(n: usize) -> Result<(u64, u64, u64), StorageError> {
    let memory = lsm::MemoryIo::new();
    let counts: &'static lsm::counted::Counts = Box::leak(Box::default());
    let names = names("grown");
    let mut files = Vec::with_capacity(2);
    for name in &names {
        files.push(lsm::counted::Counted::file(
            lsm::Io::open(&memory, name).map_err(io)?,
            lsm::counted::Class::Outbox,
            counts,
        ));
    }
    let files: [Arc<dyn lsm::File>; 2] = files
        .try_into()
        .map_err(|_| unreadable("the probe opened other than two files"))?;
    let mut outbox = Outbox::open(files)?;
    for at in 0..n {
        let id = format!("call{at:08}");
        outbox.append(&[Frame::Call {
            id: id.clone(),
            identity: "probe".to_owned(),
            path: "notes:editTitle".to_owned(),
            args: format!("{{\"id\":\"{id}\",\"title\":\"a title being typed\"}}"),
            inserts: Vec::new(),
            images: Vec::new(),
        }])?;
        outbox.reserve()?;
        outbox.append(&[Frame::Settled(vec![id])])?;
        outbox.reserve()?;
    }
    let tally = counts.read()[lsm::counted::Class::Outbox as usize];
    Ok((tally.extends, tally.truncates, tally.sizes))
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
    let names = names("typed");
    let mut files = Vec::with_capacity(2);
    for name in &names {
        files.push(lsm::counted::Counted::file(
            lsm::Io::open(&memory, name).map_err(io)?,
            lsm::counted::Class::Outbox,
            counts,
        ));
    }
    let files: [Arc<dyn lsm::File>; 2] = files
        .try_into()
        .map_err(|_| unreadable("the probe opened other than two files"))?;
    let mut outbox = Outbox::open(files)?;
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
        }
    };
    outbox.append(&[call(0, &heading, &body)])?;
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
            outbox.append(std::slice::from_ref(frame))?;
        }
        Ok(())
    })?;
    let tally = counts.read()[lsm::counted::Class::Outbox as usize].since(before);
    Ok(Typed {
        fetched: tally.fetched,
        written: tally.bytes,
    })
}
