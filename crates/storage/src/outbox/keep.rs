//! docs/spec/storage/outbox.md, Keep

use super::MAGIC;
use super::VERSION;
use super::file::AROUND;
use super::file::Place;
use super::file::Reader;
use super::file::Seal;
use super::file::Writer;
use super::io;
use super::item::ItemRecord;
use super::item::KeptItem;
use super::probe;
use super::sure::Sure;
use crate::arena::Arenas;
use crate::driver::engine;
use crate::error::StorageError;
use crate::keyspace::Keys;
use crate::keyspace::codec::Record;
use crate::keyspace::content::{Body, Content};
use crate::store::Sent;
use lsm::Cipher;
use std::sync::Arc;

const HEADER: usize = 8 + 1 + 16;
const TRAILER: usize = 8 + 4 + 4;

/// docs/spec/storage/outbox.md, Keep
pub(crate) enum Keep {
    None,
    Begun,
    Whole {
        from: [u8; 16],
        end: u64,
        sent: Sent,
    },
}

/// docs/spec/storage/outbox.md, Keep
pub(crate) struct KeepFile {
    file: Arc<dyn lsm::File>,
    cipher: Arc<Cipher>,
}

impl KeepFile {
    pub(crate) fn new(file: Arc<dyn lsm::File>, cipher: Arc<Cipher>) -> Self {
        let file = Arc::new(Sure::new(file, probe::Unreadable::default()));
        Self { file, cipher }
    }

    /// Where the first piece of a whole file lies.
    pub(crate) const FIRST: u64 = HEADER as u64;

    fn reader(&self, from: [u8; 16], place: Place, at: u64, end: u64) -> Reader {
        Reader::new(Arc::clone(&self.file), self.seal(from, place), at, end)
    }

    fn seal(&self, from: [u8; 16], place: Place) -> Seal {
        Seal {
            cipher: Arc::clone(&self.cipher),
            id: from,
            place,
        }
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn read(&self) -> Result<Keep, StorageError> {
        let size = self.file.size().map_err(io)?;
        if size == 0 {
            return Ok(Keep::None);
        }
        let mut header = [0; HEADER];
        let read = self
            .file
            .read(0, &mut header)
            .map_err(StorageError::ReadFailed)?;
        let from = header[..read]
            .strip_prefix(MAGIC)
            .and_then(|rest| rest.strip_prefix(&[VERSION]))
            .and_then(|from| <[u8; 16]>::try_from(from).ok());
        let at = size.checked_sub((AROUND + TRAILER) as u64);
        let (Some(from), Some(at)) = (from, at) else {
            return Ok(Keep::Begun);
        };
        let mut reader = self.reader(from, Place::Trailer, at, size);
        let Some(laid) = reader.frame()? else {
            return Ok(Keep::Begun);
        };
        let mut input = value::Reader::new(laid.payload());
        let mut trailer = || -> Result<_, value::Refusal> {
            Ok((
                input.array::<8>()?,
                input.array::<4>()?,
                input.array::<4>()?,
            ))
        };
        let (end, sends, lift) = trailer().map_err(|_| super::unreadable("a keep's trailer"))?;
        let end = u64::from_be_bytes(end);
        Ok(if end == at {
            Keep::Whole {
                from,
                end,
                sent: Sent {
                    sends: u32::from_be_bytes(sends),
                    lift: u32::from_be_bytes(lift),
                },
            }
        } else {
            Keep::Begun
        })
    }

    /// The items of the piece at `at`, and where the next lies; a piece that does not read holds
    /// none.
    pub(crate) fn piece(
        &self,
        from: [u8; 16],
        (at, end): (u64, u64),
    ) -> Result<(Vec<Vec<u8>>, u64), StorageError> {
        let mut reader = self.reader(from, Place::Keep, at, end);
        let mut items = Vec::new();
        if let Some(laid) = reader.frame()? {
            let mut input = value::Reader::new(laid.payload());
            while !input.rest().is_empty() {
                let item = input
                    .slice()
                    .map_err(|_| super::unreadable("a keep's piece is not its items"))?;
                items.push(item.to_vec());
            }
        } else if !reader.pass()? {
            return Ok((items, end));
        }
        Ok((items, reader.at()))
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn begin(&self, from: [u8; 16]) -> Result<Fill<'_>, StorageError> {
        self.file.truncate(0).map_err(io)?;
        let mut header = Vec::with_capacity(HEADER);
        header.extend_from_slice(MAGIC);
        header.push(VERSION);
        header.extend_from_slice(&from);
        self.file.write(0, &header).map_err(io)?;
        let writer = Writer::new(
            self.file.as_ref(),
            Self::FIRST,
            self.seal(from, Place::Keep),
        );
        Ok(Fill {
            file: self.file.as_ref(),
            writer,
            piece: value::Writer::new(),
        })
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn delete(&self) -> Result<(), StorageError> {
        self.file
            .truncate(0)
            .and_then(|()| self.file.sync())
            .map_err(io)
    }
}

/// docs/spec/storage/outbox.md, Keep
pub(crate) struct Fill<'f> {
    file: &'f dyn lsm::File,
    writer: Writer<'f>,
    piece: value::Writer<'static>,
}

impl Fill<'_> {
    pub(crate) fn item(&mut self, item: &[u8]) -> Result<(), StorageError> {
        self.piece.bytes(item);
        if self.piece.size() >= lsm::STEP {
            self.lay()?;
        }
        Ok(())
    }

    /// Writes the chunks of the file `item` stands for, its content read through the kept store;
    /// a content that does not read passes the file (docs/spec/storage/outbox.md, Keep).
    pub(crate) fn chunks(
        &mut self,
        item: &[u8],
        (arenas, snapshot): (&Arenas, &lsm::Transaction),
    ) -> Result<(), StorageError> {
        let Ok(KeptItem::File { digest, .. }) = KeptItem::decode(item) else {
            return Ok(());
        };
        let (identity, _, file) = KeptItem::key(item)?;
        let Some(content) = passed::<Content>(snapshot, &Keys::content_key(&digest))? else {
            return Ok(());
        };
        let Some(body) = passed::<Body>(snapshot, &Keys::body_key(content.id))? else {
            return Ok(());
        };
        let mut chunk = Vec::new();
        for index in 0..body.runs.count() {
            let Some(at) = body.runs.at(index) else {
                break;
            };
            chunk.clear();
            let length = Arenas::chunk(body.size, index);
            match arenas.read_into(body.arena, at, length, &mut chunk) {
                Ok(()) => {}
                Err(lsm::Error::Corrupt { .. }) => break,
                Err(error) => return Err(engine(error)),
            }
            let mut record = ItemRecord::new(&identity);
            record.chunk(&file, u64::from(index), &chunk);
            self.item(&record.finish())?;
        }
        Ok(())
    }

    fn lay(&mut self) -> Result<(), StorageError> {
        let piece = std::mem::replace(&mut self.piece, value::Writer::new()).finish();
        if !piece.is_empty() {
            self.writer.plain(&piece)?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Keep
    pub(crate) fn whole(mut self, sent: Sent) -> Result<(), StorageError> {
        self.lay()?;
        self.writer.flush()?;
        // The trailer must not reach the disk before the pieces it vouches for.
        self.file.order().map_err(io)?;
        let mut trailer = Vec::with_capacity(TRAILER);
        trailer.extend_from_slice(&self.writer.end().to_be_bytes());
        trailer.extend_from_slice(&sent.sends.to_be_bytes());
        trailer.extend_from_slice(&sent.lift.to_be_bytes());
        self.writer.sealing.place = Place::Trailer;
        self.writer.plain(&trailer)?;
        self.writer.flush()?;
        self.file.sync().map_err(io)
    }
}

/// The record at `key` of a kept store, `None` where it does not read.
fn passed<R: Record>(snapshot: &lsm::Transaction, key: &[u8]) -> Result<Option<R>, StorageError> {
    match snapshot.read(key) {
        Ok(bytes) => Ok(bytes.and_then(|bytes| R::decode(&bytes).ok())),
        Err(lsm::Error::Corrupt { .. }) => Ok(None),
        Err(error) => Err(engine(error)),
    }
}
