//! docs/spec/storage/outbox.md, Append

use super::Carry;
use super::Durability;
#[cfg(feature = "counters")]
use super::Fault;
use super::Handoff;
use super::Other;
use super::Outbox;
use super::Renew;
use super::Shelf;
#[cfg(feature = "counters")]
use super::Tear;
#[cfg(feature = "counters")]
use super::anatomy::Journal;
use super::base::UNNAMED;
use super::base::naming;
use super::file::Batched;
#[cfg(feature = "counters")]
use super::file::HEAD;
use super::file::Lay;
use super::file::Piece;
use super::file::Place;
use super::file::Reader;
use super::file::Staged;
use super::file::Taken;
use super::file::Writer;
use super::file::spare;
use super::file::zero;
use super::frame::Frame;
use super::indeterminate;
use super::io;
use super::item::ItemRecord;
use super::lost;
use super::oversized;
use super::record::BASED;
use super::record::BATCH;
use super::record::BOUND;
use super::record::CODED;
use super::record::CUT;
use super::record::ITEM;
use super::record::KEPT;
use super::record::Kept;
use super::record::Plain;
use super::record::Record;
use super::record::SETTLED;
use super::record::STORE;
use super::record::records;
use super::record::settled_write;
use super::record::unpacked;
use super::unreadable;
use super::unreplayed;
use crate::error::StorageError;
use std::borrow::Cow;
use std::sync::Arc;

impl Outbox {
    /// docs/spec/storage/outbox.md, Cut; docs/spec/storage/maintenance.md, Cut
    pub(super) fn cut(&self, last: Option<u64>) -> Result<(), StorageError> {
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
    pub(crate) fn synced(&mut self) -> Result<(), StorageError> {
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

    pub(super) fn named(&mut self) {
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

    /// docs/spec/storage/outbox.md, Withdrawn
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn withdraw(&mut self, to: u64, error: StorageError) -> StorageError {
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
                    let mut out = value::Writer::extending(std::mem::take(&mut staged.text));
                    settled_write(&mut out, run.len(), &mut Frame::settled(run));
                    staged.text = out.finish();
                }
                Frame::Bound { identity, pairs } => {
                    staged.begin(BOUND, Taken::Bound(identity, pairs))?;
                    Plain::Bound {
                        identity: Cow::Borrowed(identity),
                        pairs: Cow::Borrowed(pairs),
                    }
                    .payload(&mut staged.text);
                }
                Frame::Cut(id) => {
                    staged.begin(CUT, Taken::Cut(id))?;
                    Plain::Cut(Cow::Borrowed(id)).payload(&mut staged.text);
                }
                Frame::Cleared(_) => {}
            }
        }
        Ok(staged)
    }
}
