//! docs/spec/storage/outbox.md, Current, Rewritten

use super::Behind;
use super::Carry;
use super::Copied;
use super::Durability;
use super::FRAMES;
use super::Handoff;
use super::Other;
use super::Outbox;
use super::Probe;
use super::Reach;
use super::Shelf;
use super::Stash;
use super::compact::Compaction;
use super::compact::Pace;
use super::compact::Reread;
use super::file::COPY;
use super::file::Headed;
use super::file::Header;
use super::file::Held;
use super::file::Place;
use super::file::RESERVE;
use super::file::Reader;
use super::file::SHUT_HEADER;
use super::file::Shut;
use super::indeterminate;
use super::index::Index;
use super::io;
use super::probe;
use super::reformatted;
use super::scan::Scan;
use super::scan::repaired;
use super::scan::scan;
use super::scan::written_again;
use super::unreadable;
use super::unreplayed;
use crate::error::StorageError;
use lsm::Cipher;
use std::sync::Arc;
use std::sync::Weak;

impl Outbox {
    /// docs/spec/storage/outbox.md, Key
    pub fn open(files: [Arc<dyn lsm::File>; 4], cipher: Arc<Cipher>) -> Result<Self, StorageError> {
        let [first, second, kept, other] = files;
        let files = probe::opening([first, second], &cipher);
        let shelves = [kept, other];
        let mut headers = Vec::with_capacity(2);
        let mut other = false;
        for (index, file) in files.iter().enumerate() {
            match Header::read(file.as_ref(), &cipher)? {
                Headed::Holds(header, holding) => headers.push((index, header, holding)),
                Headed::Unread => return Err(unreplayed()),
                Headed::Other => other = true,
                Headed::Absent => {}
            }
        }
        headers.sort_unstable_by_key(|(_, header, _)| std::cmp::Reverse(header.epoch));
        let mut epochs = [None; 2];
        for (index, header, _) in &headers {
            epochs[*index] = Some(header.epoch);
        }
        let filled = [
            shelves[0].size().map_err(io)?,
            shelves[1].size().map_err(io)?,
        ];
        let floor = epochs[0].max(epochs[1]).unwrap_or(0);
        let mut outbox = Self::new(files, shelves, cipher, filled, floor);
        for (index, header, holding) in headers {
            let size = outbox.files[index].size().map_err(io)?;
            outbox.id = header.id;
            let form = outbox.sealing(Place::Calls(header.epoch));
            let scanned = match scan(&outbox.files[index], form, &header, size)? {
                Scan::Holds(scanned) => *scanned,
                Scan::Unread => return Err(unreplayed()),
                Scan::Damaged => continue,
            };
            let other = 1 - index;
            outbox.behind = Behind::opened(epochs[other]);
            outbox.current = index;
            outbox.epoch = header.epoch;
            outbox.region = (header.region, header.sum);
            (outbox.end, outbox.started, outbox.synced) = (scanned.end, scanned.end, scanned.end);
            outbox.scanned = scanned.reach(header.epoch);
            outbox.held = size;
            outbox.index = scanned.index;
            outbox.index.rows.hold();
            outbox.reopen(&header, holding, scanned.last, size)?;
            for (file, shelf) in outbox.retire.iter_mut().enumerate() {
                if !outbox.index.kept.names(file) {
                    *shelf = Shelf::Retired;
                }
            }
            outbox.other = outbox.beside(&header, epochs[other])?;
            return Ok(outbox);
        }
        if other {
            return Err(outbox.reformat()?);
        }
        outbox.id = outbox.cipher.id();
        outbox.behind = Behind::opened(epochs[1]);
        Ok(outbox)
    }

    /// docs/spec/storage/outbox.md, Frozen
    fn reformat(&self) -> Result<StorageError, StorageError> {
        for file in self.files.iter().chain(&self.shelves) {
            file.truncate(0).and_then(|()| file.sync()).map_err(io)?;
        }
        Ok(reformatted())
    }

    /// docs/spec/storage/outbox.md, Key
    fn beside(&self, header: &Header, found: Option<u64>) -> Result<Other, StorageError> {
        let earlier = match found {
            Some(epoch) => epoch > header.epoch,
            None => self.files[1 - self.current].size().map_err(io)? > 0,
        };
        Ok(if earlier {
            Other::Earlier
        } else {
            Other::Plain
        })
    }

    pub(super) fn new(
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
            current: 0,
            epoch: 0,
            end: 0,
            shut: Shut::Open,
            held: 0,
            index: Index::default(),
            filled,
            stash: Stash::Idle,
            naming: None,
            retire: [Shelf::Live; 2],
            behind: Behind::Gone,
            compaction: Compaction::Idle,
            durability: Durability::Unwritten,
            fencing: Handoff::Idle,
            started: 0,
            synced: 0,
            copied: Copied::Both,
            still: Weak::new(),
            carry: Carry::Idle,
            other: Other::Plain,
            floor,
            region: (0, lsm::Accumulator::new().finish()),
            packer: lsm::Packer::default(),
            packed: Vec::new(),
            piece: Vec::new(),
            pieces: Vec::new(),
            records: Vec::new(),
            scanned: Reach::default(),
            unsure: None,
            probe: Probe::default(),
        }
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    pub(super) fn opened(&mut self) -> Result<(), StorageError> {
        if self.shut == Shut::Open {
            return Ok(());
        }
        let header = Header::new(&self.cipher, self.id, self.epoch, self.region, Shut::Open);
        header
            .lay(self.files[self.current].as_ref())
            .map_err(|_| indeterminate())?;
        self.shut = Shut::Open;
        Ok(())
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    pub(crate) fn shut(&mut self) -> Result<(), StorageError> {
        if self.end == 0 || self.shut != Shut::Open {
            return Ok(());
        }
        self.sync()?;
        let file = self.files[self.current].as_ref();
        let end = file.size().map_err(|_| indeterminate())?;
        let shut = Shut::Closed { end };
        let header = Header::new(&self.cipher, self.id, self.epoch, self.region, shut);
        header
            .lay(file)
            .and_then(|()| file.sync())
            .map_err(|_| indeterminate())?;
        self.shut = shut;
        Ok(())
    }

    /// docs/spec/storage/lifecycle.yaml, Shut; docs/spec/storage/outbox.md, Rewritten, Order
    fn reopen(
        &mut self,
        header: &Header,
        holding: Held,
        last: Option<u64>,
        size: u64,
    ) -> Result<(), StorageError> {
        let file = Arc::clone(&self.files[self.current]);
        if last.is_none()
            && header.shut == (Shut::Closed { end: size })
            && header.twin(file.as_ref())
        {
            self.shut = header.shut;
        } else {
            if holding == Held::Second {
                repaired(file.as_ref(), header)?;
            }
            self.cut(last)?;
            written_again(file.as_ref(), header, self.end, holding)?;
        }
        self.durability = Durability::Synced;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn again(&self) -> Box<Reread> {
        let mut index = Index::sized(usize::try_from(self.index.calls).unwrap_or(0), 0);
        index.floor = self.index.floor;
        Box::new(Reread {
            index,
            reader: Reader::new(
                Arc::clone(&self.files[self.current]),
                self.sealing(Place::Calls(self.epoch)),
                FRAMES as u64,
                self.end,
            ),
            pace: Pace::new(
                self.index
                    .rows
                    .rows()
                    .map_or_else(|| self.end - FRAMES as u64, |_| 0)
                    + self.index.live(),
                self.index.live(),
            ),
        })
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
    pub(super) fn reread_share(
        &mut self,
        mut reread: Box<Reread>,
        budget: u64,
    ) -> Result<(), StorageError> {
        if self.index.rows.rows().is_none() {
            self.scan_share(&mut reread, budget)?;
            if reread.reader.at() < self.end {
                self.compaction = Compaction::Rows(reread);
                return Ok(());
            }
            let mut index = reread.index;
            if let Some((store, floor)) = self.index.floor {
                index.retire(store, floor);
            }
            self.looked(index);
            if !self.compacting() {
                self.index.waits = self.end + self.index.live();
                self.index.rows.shed();
                return Ok(());
            }
        }
        if self.unkept() || self.draining() {
            return Ok(());
        }
        self.region_begin()
    }

    /// docs/spec/storage/outbox.md, Compact; docs/spec/storage/outbox.md, Index
    fn scan_share(&self, reread: &mut Reread, budget: u64) -> Result<(), StorageError> {
        let Reread { index, reader, .. } = reread;
        reader.seek(reader.at(), self.end);
        let from = reader.at();
        while reader.at() < self.end && (reader.at() == from || reader.at() - from < budget) {
            let at = reader.at();
            let Some(frame) = reader.frame()? else {
                if !self.passed(at) || !reader.pass()? {
                    return Err(unreadable("a frame does not read back"));
                }
                index.take_rot(at, reader.at() - at);
                continue;
            };
            index.frame((frame.at, frame.length()), frame.payload())?;
        }
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Index
    fn looked(&mut self, index: Index) {
        self.index.rows = index.rows;
        self.index.called = index.called;
        self.index.listed = index.listed;
        self.index.dead = index.dead;
        self.index.calls = index.calls;
        self.index.store = index.store;
        self.index.batches = index.batches;
        self.index.batched = index.batched;
        self.index.rot = index.rot;
    }

    pub(super) fn look(&mut self) -> Result<(), StorageError> {
        if self.end == 0 {
            self.looked(Index::scanning());
            return Ok(());
        }
        let mut reread = self.again();
        self.scan_share(&mut reread, u64::MAX)?;
        self.looked(reread.index);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Rot
    fn passed(&self, at: u64) -> bool {
        self.index
            .passed
            .binary_search_by_key(&at, |&(rot, _)| {
                self.probe.sought();
                rot
            })
            .is_ok()
    }

    pub(super) fn start(&mut self) -> Result<(), StorageError> {
        self.epoch = self.next();
        self.region = (0, lsm::Accumulator::new().finish());
        let header = Header::new(&self.cipher, self.id, self.epoch, self.region, Shut::Open);
        let mut bytes = vec![0; FRAMES + 2 * RESERVE];
        bytes[..SHUT_HEADER].copy_from_slice(&header.bytes);
        bytes[COPY..FRAMES].copy_from_slice(&header.bytes);
        let file = &self.files[self.current];
        file.truncate(0).map_err(io)?;
        file.write(0, &bytes).map_err(io)?;
        self.index.passed.clear();
        self.end = FRAMES as u64;
        (self.started, self.synced) = (FRAMES as u64, FRAMES as u64);
        self.held = bytes.len() as u64;
        self.durability = self.durability.laid(self.epoch);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Reserve
    pub(crate) const fn reserving(&self) -> bool {
        self.end > 0 && self.held - self.end < RESERVE as u64
    }

    /// docs/spec/storage/maintenance.md, Growth
    pub fn reserve(&mut self) -> Result<u64, StorageError> {
        if !self.reserving() {
            return Ok(0);
        }
        self.opened()?;
        self.files[self.current]
            .write(self.held, &vec![0; RESERVE])
            .map_err(io)?;
        self.held += RESERVE as u64;
        Ok(RESERVE as u64)
    }
}
