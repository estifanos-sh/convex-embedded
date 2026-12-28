//! docs/spec/storage/outbox.md, Current, Tail

use super::FRAMES;
use super::Reach;
use super::file::COPY;
use super::file::Header;
use super::file::Held;
use super::file::Reader;
use super::file::Seal;
use super::index::Index;
use super::io;
use super::oversized;
use super::unreadable;
use crate::error::StorageError;
use std::sync::Arc;

pub(super) struct Scanned {
    pub(super) index: Index,
    pub(super) end: u64,
    pub(super) last: Option<u64>,
    /// docs/spec/storage/outbox.md, Rewritten
    pub(super) mark: u64,
}

impl Scanned {
    /// docs/spec/storage/end.md, Sync
    pub(super) fn reach(&self, epoch: u64) -> Reach {
        Reach {
            epoch,
            end: self.end,
            rots: self.index.passed.clone(),
        }
    }
}

pub(super) enum Scan {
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

/// docs/spec/storage/outbox.md, Rewritten
pub(super) fn repaired(file: &dyn lsm::File, header: &Header) -> Result<(), StorageError> {
    file.write(0, &header.bytes).map_err(io)?;
    file.order().map_err(io)
}

/// docs/spec/storage/outbox.md, Current, Incompatible
/// docs/spec/storage/outbox.md, Rewritten
pub(super) fn written_again(
    file: &dyn lsm::File,
    header: &Header,
    (mark, end): (u64, u64),
    holding: Held,
) -> Result<(), StorageError> {
    let mut buffer = vec![0; COPY];
    let mut at = mark;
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
    let whole = mark == FRAMES as u64;
    if whole || holding == Held::First {
        file.write(COPY as u64, bytes).map_err(io)?;
    }
    if whole && holding != Held::Second {
        file.order().map_err(io)?;
        file.write(0, bytes).map_err(io)?;
    }
    file.sync().map_err(io)
}

pub(super) fn scan(
    file: &Arc<dyn lsm::File>,
    form: Seal,
    header: &Header,
    size: u64,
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
    let mut mark = start;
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
                    return Ok(damaged(&reader));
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
        mark = frame.mark().unwrap_or(mark);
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
            let taken = index.frame((at, length), frame.payload());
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
    let last = reader.last_nonzero()?;
    if reader.unread {
        return Ok(Scan::Unread);
    }
    Ok(Scan::Holds(Box::new(Scanned {
        index,
        end,
        last,
        mark,
    })))
}
