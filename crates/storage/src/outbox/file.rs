//! docs/spec/storage/outbox.md, Version, Frame

use super::MAGIC;
use super::VERSION;
use super::frame::Frame;
use super::io;
use super::oversized;
use super::record::Kept;
use super::record::Plain;
use super::record::RECORD;
use super::record::Spot;
use super::unreadable;
use crate::error::StorageError;
use lsm::Cipher;
use lsm::Data;
use lsm::Kind;
use lsm::NONCE;
use lsm::TAG;
use std::sync::Arc;

/// docs/spec/storage/outbox.md, Version
pub const HEADER: usize = 36;
/// docs/spec/storage/outbox.md, Version
pub const SEALED_HEADER: usize = HEADER + 16 + NONCE + TAG;
/// docs/spec/storage/outbox.md, Version
pub(super) const SHUT_HEADER: usize = SEALED_HEADER + 8;
/// docs/spec/storage/outbox.md, Version
pub const COPY: usize = 16 * 1024;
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
pub(super) const PIECE: usize = 64 * 1024;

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
    pub(super) id: [u8; 16],
    pub(super) place: Place,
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
    pub(super) at: u64,
    pub bytes: &'a [u8],
    head: usize,
    tail: usize,
}

impl<'a> Laid<'a> {
    pub(super) fn payload(&self) -> &'a [u8] {
        &self.bytes[self.head..self.bytes.len() - self.tail]
    }

    pub(super) const fn length(&self) -> u64 {
        self.bytes.len() as u64
    }
}

/// docs/spec/storage/lifecycle.yaml, Shut
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shut {
    Open,
    Closed { end: u64 },
}

pub(crate) fn checksum(bytes: &[u8]) -> u32 {
    lsm::checksum(bytes)
}

pub(super) fn zero(file: &dyn lsm::File, at: u64, length: u64) -> Result<(), lsm::Error> {
    let zeros = vec![0; usize::try_from(length).unwrap_or(PIECE).min(PIECE)];
    let mut done = 0;
    while done < length {
        let take = usize::try_from(length - done).unwrap_or(PIECE).min(PIECE);
        file.write(at + done, &zeros[..take])?;
        done += take as u64;
    }
    Ok(())
}

pub struct Header {
    pub(super) epoch: u64,
    pub region: u64,
    pub sum: u32,
    /// docs/spec/storage/outbox.md, Left
    pub(super) left: bool,
    pub(super) shut: Shut,
    pub(super) id: [u8; 16],
    /// docs/spec/storage/outbox.md, Current
    pub(super) bytes: [u8; SHUT_HEADER],
}

impl Header {
    /// docs/spec/storage/outbox.md, Version
    pub(super) fn new(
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

    pub(super) fn write(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let bytes = &self.bytes;
        file.write(0, bytes)?;
        file.write(COPY as u64, bytes)
    }

    /// docs/spec/storage/outbox.md, Current; docs/spec/storage/lifecycle.yaml, Shut
    pub(super) fn lay(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
        let bytes = &self.bytes;
        file.write(0, bytes)?;
        file.order()?;
        file.write(COPY as u64, bytes)?;
        file.order()
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    pub(super) fn twin(&self, file: &dyn lsm::File) -> bool {
        let bytes = &self.bytes;
        [0, COPY as u64].iter().all(|&at| {
            let mut head = [0; SHUT_HEADER];
            let head = &mut head[..bytes.len()];
            file.read(at, head).is_ok_and(|read| read == bytes.len()) && head == bytes
        })
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn whole(&self, file: &dyn lsm::File) -> Result<(), lsm::Error> {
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
    pub(super) fn decode(bytes: &[u8], cipher: &Cipher) -> Result<Decoded, StorageError> {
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
pub(super) enum Decoded {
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
    pub(super) file: Arc<dyn lsm::File>,
    pub(super) form: Seal,
    pub(super) buffer: Vec<u8>,
    from: u64,
    pub(super) start: usize,
    pub(super) limit: u64,
    opened: u64,
    /// docs/spec/storage/outbox.md, Current
    pub(super) scanning: bool,
    narrow: bool,
    pub(super) unread: bool,
    /// docs/spec/storage/outbox.md, Version
    pub(super) sum: Option<lsm::Accumulator>,
    pub(super) summing: u64,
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

    pub(super) fn at(&self) -> u64 {
        self.from + self.start as u64
    }

    pub(super) fn seek(&mut self, at: u64, limit: u64) {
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

    pub(super) fn end_run(&mut self) {
        self.seek(self.limit, self.limit);
    }

    pub(super) fn pass(&mut self) -> Result<bool, StorageError> {
        let Some(total) = self.head()? else {
            return Ok(false);
        };
        self.seek(self.at() + total as u64, self.limit);
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Tail
    pub(super) fn head(&mut self) -> Result<Option<usize>, StorageError> {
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

    pub(super) fn last_nonzero(&mut self) -> Result<Option<u64>, StorageError> {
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

pub(super) struct Pieces<'f> {
    file: &'f dyn lsm::File,
    pub(super) at: u64,
    pub(super) buffer: Vec<u8>,
}

impl<'f> Pieces<'f> {
    pub(super) fn new(file: &'f dyn lsm::File, at: u64) -> Self {
        Self {
            file,
            at,
            buffer: Vec::new(),
        }
    }

    pub(super) fn end(&self) -> u64 {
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

    pub(super) fn take(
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

    pub(super) fn flush(&mut self) -> Result<(), lsm::Error> {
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
pub(super) struct Writer<'f> {
    pub(super) pieces: Pieces<'f>,
    text: Vec<u8>,
    pub(super) sealing: Seal,
    /// docs/spec/storage/outbox.md, Version
    pub(super) sum: Option<lsm::Accumulator>,
}

impl<'f> Writer<'f> {
    pub(super) fn new(file: &'f dyn lsm::File, at: u64, sealing: Seal) -> Self {
        Self {
            pieces: Pieces::new(file, at),
            text: Vec::new(),
            sealing,
            sum: None,
        }
    }

    pub(super) fn end(&self) -> u64 {
        self.pieces.end()
    }

    pub(super) fn written(&mut self, frame: &Plain<'_>) -> Result<Spot, StorageError> {
        let mut text = std::mem::take(&mut self.text);
        text.clear();
        frame.payload(&mut text);
        let size = text.len();
        let length = u32::try_from(size).map_err(|_| oversized())?;
        let mut head = [frame.kind(), 0, 0, 0, 0];
        head[1..].copy_from_slice(&length.to_be_bytes());
        let laid = self.laid(&text, &[(0, Piece::Head(head))]);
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

    pub(super) fn record(&mut self, kind: u8, body: &[u8]) -> Result<Spot, StorageError> {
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

    pub(super) fn plain(&mut self, payload: &[u8]) -> Result<(u64, u64), StorageError> {
        self.laid(payload, &[])
    }

    pub(super) fn laid(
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
    pub(super) fn carried(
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
    pub(super) fn rewind(&mut self, at: u64) {
        self.pieces.buffer.clear();
        self.pieces.at = at;
    }

    pub(super) fn write(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        self.flush()?;
        if bytes.is_empty() {
            return Ok(());
        }
        self.pieces.file.write(self.pieces.at, bytes).map_err(io)?;
        self.pieces.at += bytes.len() as u64;
        Ok(())
    }

    pub(super) fn flush(&mut self) -> Result<(), StorageError> {
        self.pieces.flush().map_err(io)
    }
}

/// docs/spec/storage/outbox.md, Batch, Append
pub(super) struct Batched<'a> {
    pub(super) store: [u8; 16],
    pub(super) sequence: u64,
    pub(super) synced: u64,
    pub(super) packed: &'a [u8],
}

pub(super) enum Piece<'a> {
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

pub(super) struct Staged<'a> {
    pub(super) text: Vec<u8>,
    pieces: Vec<(usize, Piece<'a>)>,
    records: Vec<(usize, usize, Taken<'a>)>,
    open: Option<(usize, usize, usize, Taken<'a>)>,
    spliced: usize,
}

impl<'a> Staged<'a> {
    pub(super) fn new(
        count: usize,
        mut pieces: Vec<(usize, Piece<'a>)>,
        mut records: Vec<(usize, usize, Taken<'a>)>,
    ) -> Self {
        pieces.reserve(2 * count);
        records.reserve(count);
        Self {
            text: Vec::new(),
            pieces,
            records,
            open: None,
            spliced: 0,
        }
    }

    pub(super) fn begin(&mut self, kind: u8, taken: Taken<'a>) -> Result<(), StorageError> {
        self.end()?;
        let at = self.text.len();
        self.piece(Piece::Head([kind, 0, 0, 0, 0]));
        self.open = Some((self.pieces.len() - 1, at, self.spliced, taken));
        Ok(())
    }

    pub(super) fn piece(&mut self, piece: Piece<'a>) {
        self.spliced += piece.bytes().len();
        self.pieces.push((self.text.len(), piece));
    }

    pub(super) fn end(&mut self) -> Result<(), StorageError> {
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

    pub(super) fn lay(mut self, writer: &mut Writer<'_>) -> Result<Lay<'a>, StorageError> {
        self.end()?;
        let (at, length) = if self.records.is_empty() {
            (0, 0)
        } else {
            writer.laid(&self.text, &self.pieces)?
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
pub(super) fn spare<T, U>(mut buffer: Vec<T>) -> Vec<U> {
    lsm::keep(&mut buffer);
    buffer.into_iter().filter_map(|_| None).collect()
}

pub(super) struct Lay<'a> {
    at: u64,
    length: u64,
    pub(super) records: Vec<(usize, usize, Taken<'a>)>,
    pub(super) pieces: Vec<(usize, Piece<'a>)>,
}

impl Lay<'_> {
    pub(super) const fn spot(&self, (from, size): (usize, usize)) -> Spot {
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

    pub(super) fn rest(&self) -> u64 {
        let weights: u64 = self
            .records
            .iter()
            .map(|&(from, size, _)| self.spot((from, size)).weight)
            .sum();
        self.length.saturating_sub(weights)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Taken<'a> {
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
    Cut(&'a str),
}
