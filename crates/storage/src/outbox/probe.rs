//! docs/spec/storage/outbox.md, Live; docs/spec/storage/end.md, Sync

use super::COPY;
use super::FRAMES;
use super::Outbox;
use super::file::MARK;
use super::file::Taken;
use super::file::zero;
use super::frame::Allocated;
use super::frame::Frame;
use super::frame::Outcome;
use super::frame::id_read;
use super::frame::sealed_read;
use super::frame::uncoded;
use super::indeterminate;
use super::index::Call;
use super::io;
use super::record::CODED;
use super::record::RECORD;
use super::record::Receipt;
use super::unreadable;
use crate::error::StorageError;
use crate::push::Image;
use crate::types::Claim;
use crate::types::Seals;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use value::Value;

pub use super::file::AROUND;
pub use super::file::HEAD;
pub use super::file::HEADER;
pub use super::file::Headed;
pub use super::file::Header;
pub use super::file::Held;
pub use super::file::Laid;
pub use super::file::Place;
pub use super::file::Reader;
pub use super::file::SEALED_HEADER;
pub use super::file::Seal;
pub use lsm::counted::Phase;

/// docs/spec/storage/outbox.md, Base
pub static NAMING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/storage/end.md, Sync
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

/// docs/spec/storage/outbox.md, Left
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    Header { file: usize, copy: usize },
    Headers { file: usize },
    Region,
    Frames,
    Compaction,
}

thread_local! {
    static OPENING: std::cell::RefCell<Option<(Unread, Arc<AtomicBool>)>> =
        const { std::cell::RefCell::new(None) };
}

/// docs/spec/storage/outbox.md, Left
#[must_use]
pub fn unread_at_open(read: Unread) -> Arc<AtomicBool> {
    let met = Arc::new(AtomicBool::new(false));
    OPENING.replace(Some((read, Arc::clone(&met))));
    met
}

pub(super) fn opening(
    mut files: [Arc<dyn lsm::File>; 2],
    cipher: &lsm::Cipher,
) -> [Arc<dyn lsm::File>; 2] {
    let Some((read, met)) = OPENING.take() else {
        return files;
    };
    let current = || {
        (0..files.len())
            .filter_map(|file| {
                let header = Header::read(files[file].as_ref(), cipher).ok()?.header()?;
                Some((header.epoch, file, header.region))
            })
            .max()
    };
    let first = |byte: u64| byte..byte + 1;
    let at = match read {
        Unread::Header { file, copy } => Some((file, first((copy * COPY) as u64))),
        Unread::Headers { file } => Some((file, 0..COPY as u64 + 1)),
        Unread::Region => current().map(|(_, file, _)| (file, first(FRAMES as u64))),
        Unread::Frames => current().map(|(_, file, region)| (file, first(FRAMES as u64 + region))),
        Unread::Compaction => {
            OPENING.set(Some((read, met)));
            return files;
        }
    };
    if let Some((file, bytes)) = at {
        files[file] = Arc::new(Unreadable {
            file: Arc::clone(&files[file]),
            bytes,
            met,
        });
    }
    files
}

/// docs/spec/storage/outbox.md, Left
struct Unreadable {
    file: Arc<dyn lsm::File>,
    bytes: Range<u64>,
    met: Arc<AtomicBool>,
}

impl lsm::File for Unreadable {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        if at < self.bytes.end && self.bytes.start < at + buffer.len() as u64 {
            self.met.store(true, Ordering::Relaxed);
            return Err(lsm::Error::Io {
                file: "outbox".to_owned(),
                detail: "the probe's read fails".to_owned(),
            });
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

    fn start(&self, at: u64, len: u64) -> Result<(), lsm::Error> {
        self.file.start(at, len)
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Withdrawn, Rot
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tear {
    Whole,
    Lost,
    Rots,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Clone, Copy, Default)]
pub struct Tally {
    pub begun: u64,
    pub late: u64,
}

#[derive(Default)]
pub(super) struct Probe {
    journal: Journal,
    fault: Fault,
    sought: std::cell::Cell<u64>,
    tally: Tally,
}

/// docs/spec/storage/outbox.md, Compact
#[derive(Default)]
pub(super) struct Count(std::cell::Cell<u64>);

impl Count {
    pub(super) fn add(&self, by: u64) {
        self.0.set(self.0.get() + by);
    }

    pub(super) const fn get(&self) -> u64 {
        self.0.get()
    }
}

pub(super) fn grown(buffer: &mut Vec<u8>, by: usize) {
    let _growth = Phase::enter("outbox piece buffer growth");
    buffer.reserve(by);
}

impl Probe {
    /// docs/spec/storage/outbox.md, Left
    pub(super) fn replaying(file: &mut Arc<dyn lsm::File>) -> bool {
        match OPENING.take() {
            Some((Unread::Compaction, met)) => {
                *file = Arc::new(Unreadable {
                    file: Arc::clone(file),
                    bytes: 0..u64::MAX,
                    met,
                });
                true
            }
            armed => {
                OPENING.set(armed);
                false
            }
        }
    }

    /// docs/spec/storage/outbox.md, Base
    pub(super) fn naming() {
        NAMING.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(super) fn sought(&self) {
        self.sought.set(self.sought.get() + 1);
    }

    pub(super) const fn begun(&mut self, by: u64) {
        self.tally.begun += by;
    }

    pub(super) const fn late(&mut self, by: u64) {
        self.tally.late += by;
    }

    /// docs/spec/storage/outbox.md, Live
    pub(super) fn taken(&mut self, taken: Taken<'_>) {
        if let Journal::On(changed) = &mut self.journal {
            changed.take(taken);
        }
    }

    pub(super) fn unwatch(&mut self) {
        self.journal = Journal::Off;
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    pub(super) fn unstaged(&mut self) -> bool {
        let unstaged = self.fault == Fault::Unstaged;
        if unstaged {
            self.fault = Fault::Sound;
        }
        unstaged
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    pub(super) const fn uncut(&self) -> bool {
        matches!(self.fault, Fault::Uncut(_))
    }

    /// docs/spec/storage/outbox.md, Withdrawn, Rot
    pub(super) fn tear(&mut self, file: &dyn lsm::File, end: u64, to: u64) -> bool {
        let Fault::Uncut(tear) = std::mem::take(&mut self.fault) else {
            return false;
        };
        match tear {
            Tear::Whole => {}
            Tear::Lost => drop(zero(file, end, to.saturating_sub(end))),
            Tear::Rots => {
                let at = end + HEAD as u64;
                let mut byte = [0];
                if at < to && file.read(at, &mut byte).is_ok() {
                    drop(file.write(at, &[!byte[0]]));
                }
            }
        }
        true
    }

    /// docs/spec/storage/end.md, Sync
    pub(super) fn faulted(&mut self, file: &dyn lsm::File, synced: u64, end: u64) -> bool {
        self.meet(file, synced, end).is_err()
    }

    fn meet(&mut self, file: &dyn lsm::File, synced: u64, end: u64) -> Result<(), StorageError> {
        if !matches!(
            self.fault,
            Fault::Fails | Fault::Loses | Fault::Keeps | Fault::Rots
        ) {
            return Ok(());
        }
        let mut frames = Vec::new();
        let mut at = synced;
        while at < end {
            frames.push(at);
            let mut head = [0; 4];
            file.read(at, &mut head).map_err(io)?;
            at += u64::from(u32::from_be_bytes(head)) + AROUND as u64;
        }
        let wipe = |at: u64| drop(zero(file, at, end.saturating_sub(at)));
        let some = !frames.is_empty();
        let (kept, lost) = match self.fault {
            Fault::Loses => {
                wipe(synced);
                (false, some)
            }
            Fault::Keeps => {
                wipe(frames.get(1).copied().unwrap_or(end));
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
}

impl Outbox {
    /// docs/spec/storage/end.md, Sync
    pub const fn fail(&mut self, fault: Fault) {
        self.probe.fault = fault;
    }

    /// docs/spec/storage/end.md, Sync
    pub(crate) const fn fault(&self) -> Fault {
        self.probe.fault
    }

    pub fn due(&self) -> bool {
        self.end > 0 && self.compacting()
    }

    pub fn probe(&mut self, frames: &[Frame]) -> Result<u64, StorageError> {
        self.append(frames)
    }

    /// docs/spec/storage/outbox.md, Rot
    pub(crate) fn rot_base(&mut self) -> Result<bool, StorageError> {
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
    pub const fn tally(&self) -> Tally {
        self.probe.tally
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn counted(&mut self) -> Result<usize, StorageError> {
        Ok(self
            .rows()?
            .stood
            .iter()
            .filter(|stood| stood.counted)
            .count())
    }

    /// docs/spec/storage/outbox.md, Frame, Records, Coded
    pub(crate) fn anatomy(&mut self) -> Result<Anatomy, StorageError> {
        self.sync()?;
        let mut anatomy = Anatomy {
            file: self.end,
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
            anatomy.sealing += frame.length() - payload.len() as u64 + MARK as u64;
            let mut at = MARK;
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
    pub(crate) fn watch(&mut self) {
        self.probe.journal = Journal::On(Changed::default());
    }

    /// docs/spec/storage/outbox.md, Live
    pub(crate) fn drained(&mut self) -> Option<Changed> {
        match &mut self.probe.journal {
            Journal::Off => None,
            Journal::On(changed) => Some(std::mem::take(changed)),
        }
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn call(&mut self, id: &str) -> Result<Option<Queued>, StorageError> {
        self.rows()?;
        let rows = self.index.rows.rows();
        rows.and_then(|rows| rows.calls.get(*rows.at.get(id)?)?.as_ref())
            .map(|call| self.queued(call))
            .transpose()
    }

    /// docs/spec/storage/outbox.md, Live, Renames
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
    pub fn vacated(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.vacated.iter().count())
    }

    /// docs/spec/storage/outbox.md, Rot
    pub fn sought(&self) -> u64 {
        self.probe.sought.get()
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn live(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.calls.iter().flatten().count())
    }
}

impl Frame {
    /// docs/spec/storage/outbox.md, Coded
    #[expect(
        clippy::too_many_arguments,
        reason = "docs/spec/storage/outbox.md, Coded"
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
}

impl Headed {
    pub fn header(self) -> Option<Header> {
        match self {
            Self::Holds(header, _) => Some(header),
            Self::Absent | Self::Unread | Self::Other => None,
        }
    }
}

/// docs/spec/storage/outbox.md, Frame, Records, Coded
#[derive(Default, Debug)]
pub struct Anatomy {
    pub file: u64,
    pub(crate) frames: u64,
    pub sealing: u64,
    pub(crate) heads: u64,
    pub(crate) kinds: std::collections::BTreeMap<u8, u64>,
    pub calls: u64,
    pub live: u64,
    pub dead: u64,
    pub(crate) parts: std::collections::BTreeMap<&'static str, u64>,
}

/// docs/spec/storage/outbox.md, Live
#[derive(Default)]
enum Journal {
    #[default]
    Off,
    On(Changed),
}

/// docs/spec/storage/outbox.md, Live, Renames
#[derive(Default)]
pub struct Changed {
    pub calls: std::collections::BTreeSet<String>,
    /// docs/spec/storage/outbox.md, Live, Renames
    pub renamed: Vec<(String, String, String)>,
}

impl Changed {
    pub(super) fn take(&mut self, taken: Taken<'_>) {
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
            | Taken::Kept(_)
            | Taken::Cut(_) => {}
        }
    }
}

/// docs/spec/storage/outbox.md, Live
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

impl Anatomy {
    pub(super) fn coded(&mut self, body: &[u8]) -> Result<(), value::Refusal> {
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
