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

use crate::error::StorageError;
use crate::json;
use crate::push::Image;

/// The format's version this build writes and reads.
const VERSION: u8 = 3;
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
    StorageError::IncompatibleStore(format!(
        "the outbox cannot be read: {detail}; it was preserved"
    ))
}

#[cold]
#[inline(never)]
fn io(error: lsm::Error) -> StorageError {
    StorageError::Engine(error)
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
    /// A row's base, the plain values a call's run left in it, as Convex JSON: each later image
    /// of the row in its partition is what its write changed against it.
    Base {
        identity: Cow<'a, str>,
        table: Cow<'a, str>,
        row: Cow<'a, str>,
        value: String,
    },
    Settled(Cow<'a, [String]>),
    Bound(Cow<'a, [(String, String)]>),
}

impl Written<'_> {
    fn payload(&self) -> String {
        let mut out = String::new();
        match self {
            Self::Call {
                id,
                identity,
                path,
                args,
                inserts,
                images,
            } => {
                out.push_str("{\"call\":");
                json::write_text(id, &mut out);
                out.push_str(",\"identity\":");
                json::write_text(identity, &mut out);
                out.push_str(",\"path\":");
                json::write_text(path, &mut out);
                out.push_str(",\"args\":");
                out.push_str(args);
                out.push_str(",\"inserts\":");
                pairs(inserts, &mut out);
                out.push_str(",\"images\":");
                out.push_str(images);
                out.push('}');
            }
            Self::Base {
                identity,
                table,
                row,
                value,
            } => {
                out.push_str("{\"base\":[");
                json::write_text(table, &mut out);
                out.push(',');
                json::write_text(row, &mut out);
                out.push(',');
                out.push_str(value);
                out.push_str("],\"identity\":");
                json::write_text(identity, &mut out);
                out.push('}');
            }
            Self::Settled(ids) => {
                out.push_str("{\"settled\":[");
                for (index, id) in ids.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    json::write_text(id, &mut out);
                }
                out.push_str("]}");
            }
            Self::Bound(bound) => {
                out.push_str("{\"bound\":");
                pairs(bound, &mut out);
                out.push('}');
            }
        }
        out
    }

    /// Appends the frame to `out`: its payload's length and checksum, then the payload.
    fn write(&self, out: &mut Vec<u8>) {
        let payload = self.payload();
        let length = u32::try_from(payload.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&checksum(payload.as_bytes()).to_be_bytes());
        out.extend_from_slice(payload.as_bytes());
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
            return Ok(Written::Base {
                identity: Cow::Owned(string(required("identity")?)?),
                table: Cow::Owned(string(table.get())?),
                row: Cow::Owned(string(row.get())?),
                value: value.get().to_owned(),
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
        Err(unreadable("a frame of a kind this version does not hold"))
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

/// Where a base frame lies in the current file, and how many live calls stand on it: one no
/// live call stands on is dead.
struct Base {
    at: u64,
    length: u64,
    uses: usize,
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
        let mut best: Option<(usize, Header, Vec<u8>)> = None;
        for (index, file) in files.iter().enumerate() {
            let bytes = whole(file.as_ref())?;
            let Some(header) = Header::decode(&bytes)? else {
                continue;
            };
            let region = usize::try_from(header.region).unwrap_or(usize::MAX);
            let held = bytes
                .get(HEADER..HEADER.saturating_add(region))
                .is_some_and(|region| checksum(region) == header.sum);
            if held
                && best
                    .as_ref()
                    .is_none_or(|(_, best, _)| header.epoch > best.epoch)
            {
                best = Some((index, header, bytes));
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
                &Written::decode(payload)?,
                at as u64,
                (FRAME + length) as u64,
            )?;
            at += FRAME + length;
        }
        Ok(at as u64)
    }

    /// Takes a frame lying at `at` into the index.
    fn take(&mut self, frame: &Written<'_>, at: u64, length: u64) -> Result<(), StorageError> {
        match frame {
            Written::Call {
                id,
                identity,
                images,
                ..
            } => {
                // A call appended again stands where it first stood; its later frame is dead.
                if self.at.contains_key(id.as_ref()) {
                    self.dead += length;
                    return Ok(());
                }
                let mut bases = Vec::new();
                for (table, row, written) in rows(images)? {
                    if !written {
                        continue;
                    }
                    let base = *self
                        .newest
                        .get(&(identity.to_string(), table, row))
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
                self.at.insert(id.to_string(), self.calls.len());
                self.calls.push(Some(Call {
                    id: id.to_string(),
                    identity: identity.to_string(),
                    at,
                    length,
                    bases,
                }));
            }
            Written::Base {
                identity,
                table,
                row,
                ..
            } => {
                self.dead += length;
                self.newest.insert(
                    (identity.to_string(), table.to_string(), row.to_string()),
                    self.bases.len(),
                );
                self.bases.push(Base {
                    at,
                    length,
                    uses: 0,
                });
            }
            Written::Settled(ids) => {
                self.dead += length;
                for id in ids.iter() {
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
            Written::Bound(pairs) => {
                self.dead += length;
                self.bound.extend(
                    pairs
                        .iter()
                        .map(|(local, hosted)| (local.clone(), hosted.clone())),
                );
            }
        }
        Ok(())
    }

    /// Appends `frames` in one write at the current file's end, then compacts the file once its
    /// dead bytes weigh as much as its live ones and a sync has made it the one a power cut keeps.
    /// A call's image of a row with no base in its partition writes the row's base first; every
    /// other is written as what it changed against its row's newest base.
    pub(crate) fn append(&mut self, frames: &[Frame]) -> Result<(), StorageError> {
        if frames.is_empty() {
            return Ok(());
        }
        if self.end == 0 {
            self.start()?;
        }
        let mut written = Vec::with_capacity(frames.len());
        // The bases this append writes, each the image of a call it carries, by frame and image.
        let mut fresh: FxHashMap<Row, (usize, usize)> = FxHashMap::default();
        for (at, frame) in frames.iter().enumerate() {
            match frame {
                Frame::Call {
                    id,
                    identity,
                    path,
                    args,
                    inserts,
                    ..
                } => {
                    let images = self.images(frames, at, &mut fresh, &mut written)?;
                    written.push(Written::Call {
                        id: Cow::Borrowed(id),
                        identity: Cow::Borrowed(identity),
                        path: Cow::Borrowed(path),
                        args: Cow::Borrowed(args),
                        inserts: Cow::Borrowed(inserts),
                        images,
                    });
                }
                Frame::Settled(ids) => written.push(Written::Settled(Cow::Borrowed(ids))),
                Frame::Bound(pairs) => written.push(Written::Bound(Cow::Borrowed(pairs))),
            }
        }
        let mut bytes = Vec::new();
        let mut spans = Vec::with_capacity(written.len());
        for frame in &written {
            let at = bytes.len();
            frame.write(&mut bytes);
            spans.push((at, bytes.len() - at));
        }
        self.files[self.current]
            .write(self.end, &bytes)
            .map_err(io)?;
        self.written = true;
        let base = self.end;
        for (frame, (at, length)) in written.iter().zip(spans) {
            self.take(frame, base + at as u64, length as u64)?;
        }
        self.end = base + bytes.len() as u64;
        self.held = self.held.max(self.end);
        if self.dead >= self.live.max(RESERVE as u64) {
            // A compaction overwrites the file a power cut falls back to, which is safe once the
            // current one is durable, or when no call is live for either to keep.
            if self.live > 0 && !self.durable {
                self.sync()?;
            }
            self.compact()?;
        }
        Ok(())
    }

    /// The `images` text of call `at` of `frames`: each row it wrote as what its write changed
    /// against the row's newest base in its partition, a base this append writes before it
    /// (`fresh`) or one the file holds. A row with neither gets its base, the image whole, pushed
    /// to `written` first.
    fn images<'a>(
        &self,
        frames: &'a [Frame],
        at: usize,
        fresh: &mut FxHashMap<Row, (usize, usize)>,
        written: &mut Vec<Written<'a>>,
    ) -> Result<String, StorageError> {
        let Some(Frame::Call {
            identity, images, ..
        }) = frames.get(at)
        else {
            return Ok(String::from("[]"));
        };
        let mut text = String::from("[");
        for (index, image) in images.iter().enumerate() {
            if index > 0 {
                text.push(',');
            }
            let (table, row_id, value, creation_time) = match image {
                Image::Deleted { table, row_id } => {
                    text.push('[');
                    json::write_text(table, &mut text);
                    text.push(',');
                    json::write_text(row_id, &mut text);
                    text.push(']');
                    continue;
                }
                Image::Value {
                    table,
                    row_id,
                    value,
                    creation_time,
                    ..
                } => (table, row_id, value, *creation_time),
            };
            let Value::Object(whole) = value else {
                return Err(StorageError::Unsatisfiable(
                    "an image's value is not an object".to_owned(),
                ));
            };
            let row = (identity.clone(), table.clone(), row_id.clone());
            let filed;
            let base = if let Some(base) = fresh
                .get(&row)
                .and_then(|&(frame, image)| fresh_value(frames, frame, image))
            {
                base
            } else if let Some(&base) = self.newest.get(&row) {
                filed = self.base(base)?;
                &filed
            } else {
                let mut held = String::new();
                json::write(value, &mut held);
                written.push(Written::Base {
                    identity: Cow::Borrowed(identity),
                    table: Cow::Borrowed(table),
                    row: Cow::Borrowed(row_id),
                    value: held,
                });
                fresh.insert(row, (at, index));
                whole
            };
            delta(table, row_id, creation_time, base, whole, &mut text);
        }
        text.push(']');
        Ok(text)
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
                    frames.push(self.base_frame(base)?);
                }
            }
            frames.push(self.frame(call)?);
        }
        let mut region = Vec::new();
        let mut spans = Vec::with_capacity(frames.len());
        for frame in &frames {
            let at = HEADER + region.len();
            frame.write(&mut region);
            spans.push((at, HEADER + region.len() - at));
        }
        let length = region.len();
        let other = 1 - self.current;
        let header = Header {
            epoch: self.epoch + 1,
            region: length as u64,
            sum: checksum(&region),
        };
        region.resize(length + RESERVE, 0);
        let file = &self.files[other];
        file.truncate(0).map_err(io)?;
        file.write(HEADER as u64, &region).map_err(io)?;
        file.write(0, &header.encode()).map_err(io)?;
        self.current = other;
        self.epoch += 1;
        self.end = (HEADER + length) as u64;
        self.held = (HEADER + region.len()) as u64;
        self.calls.clear();
        self.at.clear();
        self.bases.clear();
        self.newest.clear();
        self.bound.clear();
        self.live = 0;
        self.dead = 0;
        for (frame, (at, length)) in frames.iter().zip(spans) {
            self.take(frame, at as u64, length as u64)?;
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
    fn base_frame(&self, base: usize) -> Result<Written<'static>, StorageError> {
        let held = &self.bases[base];
        let Written::Base {
            identity,
            table,
            row,
            value,
        } = self.read_at(held.at, held.length)?
        else {
            return Err(unreadable("a base's frame holds another kind"));
        };
        if self.bound.is_empty() {
            return Ok(Written::Base {
                identity,
                table,
                row,
                value,
            });
        }
        let mut renamed = json::value(&value)?;
        rename(&mut renamed, &self.bound);
        let mut value = String::new();
        json::write(&renamed, &mut value);
        Ok(Written::Base {
            identity,
            table,
            row: Cow::Owned(resolve(&self.bound, &row).to_owned()),
            value,
        })
    }

    /// The plain values base `base` holds, as the file names them.
    fn base(&self, base: usize) -> Result<Object, StorageError> {
        let held = &self.bases[base];
        let Written::Base { value, .. } = self.read_at(held.at, held.length)? else {
            return Err(unreadable("a base's frame holds another kind"));
        };
        match json::value(&value)? {
            Value::Object(fields) => Ok(fields),
            _ => Err(unreadable("a base is not an object")),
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

    /// Makes every frame written so far durable.
    pub(crate) fn sync(&mut self) -> Result<(), StorageError> {
        if self.written {
            self.files[self.current].sync().map_err(io)?;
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
            self.files[self.current].order().map_err(io)?;
            self.written = false;
        }
        self.durable = true;
        Ok(written)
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
                let mut whole = self.base(*bases.next().ok_or_else(shape)?)?;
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

/// The value of image `image` of call `frame` in `frames`, when it is an object.
fn fresh_value(frames: &[Frame], frame: usize, image: usize) -> Option<&Object> {
    let Some(Frame::Call { images, .. }) = frames.get(frame) else {
        return None;
    };
    match images.get(image) {
        Some(Image::Value {
            value: Value::Object(fields),
            ..
        }) => Some(fields),
        _ => None,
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

/// The growth probe: `n` round trips of a replicated write, each a call and then its `settled`,
/// with a host's step after each writing the zeros it calls for. Answers the writes that grew the
/// current file and the truncates, over every round trip.
#[cfg(feature = "bench")]
pub fn grown(n: usize) -> Result<(u64, u64), StorageError> {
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
    Ok((tally.extends, tally.truncates))
}
