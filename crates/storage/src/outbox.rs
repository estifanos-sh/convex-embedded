//! The outbox: every replicated write the deployment has not answered, as the plain Convex call
//! it was, in a format frozen for good (docs/laws/contracts.md, "The outbox"). It lives in two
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

use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::Value;

use crate::error::StorageError;
use crate::json;
use crate::push::Image;

/// The format's version this build writes: what each version means never changes, and every
/// earlier one is read too.
const VERSION: u8 = 2;
const MAGIC: &[u8; 8] = b"CEOUTBOX";
/// Magic, version, three zero bytes, epoch, region length, region checksum, header checksum.
const HEADER: usize = 36;
/// A frame's length and checksum, before its payload.
const FRAME: usize = 8;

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

/// One record the outbox appends.
#[derive(Clone)]
pub(crate) enum Frame {
    /// A replicated write the store committed: its mutation id, the identity partition it was
    /// written in, the function's path, its arguments as Convex JSON, the ids of the rows its
    /// run inserted, by table, in order, and the plain values its run left in each row it wrote
    /// (`images`, a JSON array; version 1 wrote none).
    Call {
        id: String,
        identity: String,
        path: String,
        args: String,
        inserts: Vec<(String, String)>,
        images: String,
    },
    /// Writes the deployment answered, or that left the store unsent: none is replayed again.
    Settled(Vec<String>),
    /// Renames of the ids calls name: a row an answered write inserted, from the device's id to
    /// the hosted id the deployment gave it, or a row a replay inserts, from the id its call
    /// recorded to the one the replay minted. A later call's arguments and inserts are read
    /// through them.
    Bound(Vec<(String, String)>),
}

impl Frame {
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

    fn decode(payload: &[u8]) -> Result<Self, StorageError> {
        let text = std::str::from_utf8(payload).map_err(|_| unreadable("a frame is not UTF-8"))?;
        let fields = json::object(text).map_err(|_| unreadable("a frame is not a JSON object"))?;
        let field = |name: &str| fields.get(name).map(|raw| raw.get());
        if let Some(id) = field("call") {
            let required =
                |name: &str| field(name).ok_or_else(|| unreadable("a call lacks a field"));
            return Ok(Self::Call {
                id: string(id)?,
                identity: string(required("identity")?)?,
                path: string(required("path")?)?,
                args: required("args")?.to_owned(),
                inserts: pairs_decode(required("inserts")?)?,
                images: field("images").unwrap_or("[]").to_owned(),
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
                .collect::<Result<_, _>>()
                .map(Self::Settled);
        }
        if let Some(bound) = field("bound") {
            return pairs_decode(bound).map(Self::Bound);
        }
        Err(unreadable("a frame of a kind no version holds"))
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
    version: u8,
    epoch: u64,
    region: u64,
    sum: u32,
}

impl Header {
    fn encode(&self) -> [u8; HEADER] {
        let mut out = [0u8; HEADER];
        out[..8].copy_from_slice(MAGIC);
        out[8] = self.version;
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
        if !(1..=VERSION).contains(&head[8]) || head[9..12] != [0, 0, 0] {
            return Err(unreadable(&format!(
                "version {} is not one this build reads",
                head[8]
            )));
        }
        Ok(Some(Self {
            version: head[8],
            epoch: long(12),
            region: long(20),
            sum: word(28),
        }))
    }
}

/// Where a live call's frame lies in the current file.
struct Call {
    id: String,
    identity: String,
    at: u64,
    length: u64,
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
    /// The version the current file's header names: a file of an earlier one is compacted into
    /// this build's before anything is appended to it.
    version: u8,
    epoch: u64,
    /// Where the next frame goes in the current file.
    end: u64,
    /// The calls of the current file in file order, `None` once settled.
    calls: Vec<Option<Call>>,
    at: FxHashMap<String, usize>,
    bound: FxHashMap<String, String>,
    /// Bytes of the live calls' frames, and of everything else past the header.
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
            version: VERSION,
            epoch: 0,
            end: 0,
            calls: Vec::new(),
            at: FxHashMap::default(),
            bound: FxHashMap::default(),
            live: 0,
            dead: 0,
            written: false,
            durable: false,
        };
        if let Some((index, header, bytes)) = best {
            outbox.current = index;
            outbox.version = header.version;
            outbox.epoch = header.epoch;
            outbox.end = outbox.scan(&bytes)?;
        }
        Ok(outbox)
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
            self.take(&Frame::decode(payload)?, at as u64, (FRAME + length) as u64);
            at += FRAME + length;
        }
        Ok(at as u64)
    }

    /// Takes a frame lying at `at` into the index.
    fn take(&mut self, frame: &Frame, at: u64, length: u64) {
        match frame {
            Frame::Call { id, identity, .. } => {
                // A call appended again stands where it first stood; its later frame is dead.
                if self.at.contains_key(id) {
                    self.dead += length;
                    return;
                }
                self.live += length;
                self.at.insert(id.clone(), self.calls.len());
                self.calls.push(Some(Call {
                    id: id.clone(),
                    identity: identity.clone(),
                    at,
                    length,
                }));
            }
            Frame::Settled(ids) => {
                self.dead += length;
                for id in ids {
                    if let Some(call) = self
                        .at
                        .remove(id)
                        .and_then(|index| self.calls[index].take())
                    {
                        self.live -= call.length;
                        self.dead += call.length;
                    }
                }
            }
            Frame::Bound(pairs) => {
                self.dead += length;
                self.bound.extend(
                    pairs
                        .iter()
                        .map(|(local, hosted)| (local.clone(), hosted.clone())),
                );
            }
        }
    }

    /// Appends `frames` in one write at the current file's end, then compacts the file once its
    /// dead bytes weigh as much as its live ones and a sync has made it the one a power cut keeps.
    pub(crate) fn append(&mut self, frames: &[Frame]) -> Result<(), StorageError> {
        if frames.is_empty() {
            return Ok(());
        }
        if self.end == 0 {
            self.start()?;
        } else if self.version != VERSION {
            if self.live > 0 && !self.durable {
                self.sync()?;
            }
            self.compact()?;
        }
        let mut bytes = Vec::new();
        let mut spans = Vec::with_capacity(frames.len());
        for frame in frames {
            let at = bytes.len();
            frame.write(&mut bytes);
            spans.push((at, bytes.len() - at));
        }
        self.files[self.current]
            .write(self.end, &bytes)
            .map_err(io)?;
        self.written = true;
        let base = self.end;
        for (frame, (at, length)) in frames.iter().zip(spans) {
            self.take(frame, base + at as u64, length as u64);
        }
        self.end = base + bytes.len() as u64;
        if self.dead > 0 && self.dead >= self.live {
            // A compaction overwrites the file a power cut falls back to, which is safe once the
            // current one is durable, or when no call is live for either to keep.
            if self.live > 0 && !self.durable {
                self.sync()?;
            }
            self.compact()?;
        }
        Ok(())
    }

    /// Makes the current file hold a header of the next epoch and nothing else.
    fn start(&mut self) -> Result<(), StorageError> {
        self.epoch += 1;
        let header = Header {
            version: VERSION,
            epoch: self.epoch,
            region: 0,
            sum: checksum(&[]),
        };
        let file = &self.files[self.current];
        file.truncate(0).map_err(io)?;
        file.write(0, &header.encode()).map_err(io)?;
        self.end = HEADER as u64;
        self.version = VERSION;
        self.written = true;
        Ok(())
    }

    /// Writes the live calls, every binding applied to their arguments, as the region of the
    /// other file under the next epoch, which then is the current one. The file left keeps
    /// everything it held, for a power cut before the next sync to fall back to.
    fn compact(&mut self) -> Result<(), StorageError> {
        let mut region = Vec::new();
        let mut calls = Vec::with_capacity(self.calls.len());
        for call in self.calls.iter().flatten() {
            let frame = self.frame(call)?;
            let at = HEADER + region.len();
            frame.write(&mut region);
            calls.push(Call {
                id: call.id.clone(),
                identity: call.identity.clone(),
                at: at as u64,
                length: (HEADER + region.len() - at) as u64,
            });
        }
        let other = 1 - self.current;
        let header = Header {
            version: VERSION,
            epoch: self.epoch + 1,
            region: region.len() as u64,
            sum: checksum(&region),
        };
        let file = &self.files[other];
        file.truncate(0).map_err(io)?;
        file.write(HEADER as u64, &region).map_err(io)?;
        file.write(0, &header.encode()).map_err(io)?;
        self.current = other;
        self.version = VERSION;
        self.epoch += 1;
        self.end = (HEADER + region.len()) as u64;
        self.at = calls
            .iter()
            .enumerate()
            .map(|(index, call)| (call.id.clone(), index))
            .collect();
        self.live = region.len() as u64;
        self.dead = 0;
        self.calls = calls.into_iter().map(Some).collect();
        self.bound.clear();
        self.written = true;
        self.durable = false;
        Ok(())
    }

    /// The call frame `call` is, its arguments and inserts read through every rename.
    fn frame(&self, call: &Call) -> Result<Frame, StorageError> {
        let payload = self.payload(call)?;
        let Frame::Call {
            id,
            identity,
            path,
            args,
            inserts,
            images,
        } = Frame::decode(&payload)?
        else {
            return Err(unreadable("a call's frame holds another kind"));
        };
        if self.bound.is_empty() {
            return Ok(Frame::Call {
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
        Ok(Frame::Call {
            id,
            identity,
            path,
            args,
            inserts: inserts
                .into_iter()
                .map(|(table, row)| {
                    let named = resolve(&self.bound, &row).to_owned();
                    (table, named)
                })
                .collect(),
            images: images_write(&images_read(&images, &self.bound)?),
        })
    }

    fn payload(&self, call: &Call) -> Result<Vec<u8>, StorageError> {
        let length = usize::try_from(call.length).unwrap_or(usize::MAX);
        let mut bytes = vec![0; length];
        let read = self.files[self.current]
            .read(call.at, &mut bytes)
            .map_err(io)?;
        if read != length {
            return Err(unreadable("a call's frame is cut short"));
        }
        Ok(bytes.split_off(FRAME))
    }

    /// Makes every frame written so far durable: a fence of the store syncs this first.
    pub(crate) fn sync(&mut self) -> Result<(), StorageError> {
        if self.written {
            self.files[self.current].sync().map_err(io)?;
            self.written = false;
        }
        self.durable = true;
        Ok(())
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

    /// The live call `id`, read whole, its arguments read through every binding.
    pub(crate) fn read(&self, id: &str) -> Result<Option<Carried>, StorageError> {
        let Some(call) = self
            .at
            .get(id)
            .and_then(|&index| self.calls[index].as_ref())
        else {
            return Ok(None);
        };
        let Frame::Call {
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
        Ok(Some(Carried {
            id,
            path,
            args: json::value(&args)?,
            inserts,
            images: images_read(&images, &FxHashMap::default())?,
        }))
    }
}

/// The images a call frame's `images` text holds, every id in them read through `names`. Each
/// item is read on its own, so a row's value nests no deeper than the store holds it.
fn images_read(text: &str, names: &FxHashMap<String, String>) -> Result<Vec<Image>, StorageError> {
    let shape = || unreadable("an image is not [table, row] or [table, row, time, value]");
    json::array(text)?
        .into_iter()
        .map(|item| {
            let parts = json::array(item.get())?;
            let (table, row) = match (parts.first(), parts.get(1)) {
                (Some(table), Some(row)) => (string(table.get())?, string(row.get())?),
                _ => return Err(shape()),
            };
            let row_id = resolve(names, &row).to_owned();
            match (parts.get(2), parts.get(3), parts.len()) {
                (None, None, 2) => Ok(Image::Deleted { table, row_id }),
                (Some(time), Some(value), 4) => {
                    let json::Json::Number(time) = json::read(time.get())? else {
                        return Err(shape());
                    };
                    let mut value = json::value(value.get())?;
                    rename(&mut value, names);
                    Ok(Image::Value {
                        table,
                        row_id,
                        value,
                        collaborative: Vec::new(),
                        creation_time: time.as_f64().ok_or_else(shape)?,
                    })
                }
                _ => Err(shape()),
            }
        })
        .collect()
}

/// The `images` text of a call frame.
pub(crate) fn images_write(images: &[Image]) -> String {
    let mut out = String::from("[");
    for (index, image) in images.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        match image {
            Image::Value {
                table,
                row_id,
                value,
                creation_time,
                ..
            } => {
                json::write_text(table, &mut out);
                out.push(',');
                json::write_text(row_id, &mut out);
                out.push(',');
                json::write(&Value::Float64(*creation_time), &mut out);
                out.push(',');
                json::write(value, &mut out);
            }
            Image::Deleted { table, row_id } => {
                json::write_text(table, &mut out);
                out.push(',');
                json::write_text(row_id, &mut out);
            }
        }
        out.push(']');
    }
    out.push(']');
    out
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
