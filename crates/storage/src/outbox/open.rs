//! docs/spec/storage/outbox.md, Current, Rewritten

use super::Behind;
use super::Carry;
use super::Copied;
use super::Durability;
use super::FRAMES;
#[cfg(feature = "counters")]
use super::Fault;
use super::Handoff;
use super::Other;
use super::Outbox;
use super::Reach;
use super::Renew;
use super::Shelf;
use super::Stash;
#[cfg(feature = "counters")]
use super::Tally;
use super::aborted;
#[cfg(feature = "counters")]
use super::anatomy::Journal;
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
use super::file::Seal;
use super::file::Shut;
use super::indeterminate;
use super::index::Index;
use super::io;
use super::reformatted;
use super::rejoin::Rejoin;
use super::scan::Scan;
use super::scan::repaired;
use super::scan::scan;
use super::scan::written_again;
use super::unreadable;
use super::unrenewed;
use crate::error::StorageError;
use lsm::Cipher;
use rustc_hash::FxHashSet;
use std::sync::Arc;
use std::sync::Weak;

impl Outbox {
    /// docs/spec/storage/outbox.md, Key
    pub fn open(files: [Arc<dyn lsm::File>; 4], cipher: Arc<Cipher>) -> Result<Self, StorageError> {
        let [first, second, kept, other] = files;
        let files = [first, second];
        let shelves = [kept, other];
        let mut headers = Vec::with_capacity(2);
        let mut unread = [false; 2];
        let mut other = false;
        for (index, file) in files.iter().enumerate() {
            match Header::read(file.as_ref(), &cipher)? {
                Headed::Holds(header, holding) => headers.push((index, header, holding)),
                Headed::Unread => unread[index] = true,
                Headed::Other => other = true,
                Headed::Absent => {}
            }
        }
        headers
            .sort_unstable_by_key(|(_, header, _)| std::cmp::Reverse((header.left, header.epoch)));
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
        let mut headers: Vec<Option<(usize, Header, Held)>> =
            headers.into_iter().map(Some).collect();
        for slot in 0..headers.len() {
            let Some((index, header, holding)) = headers[slot].take() else {
                continue;
            };
            let size = outbox.files[index].size().map_err(io)?;
            outbox.id = header.id;
            let form = outbox.sealing(Place::Calls(header.epoch));
            let scanned = match scan(&outbox.files[index], form, &header, size, header.left)? {
                Scan::Holds(scanned) => *scanned,
                Scan::Unread => {
                    unread[index] = true;
                    continue;
                }
                Scan::Damaged => continue,
            };
            let other = 1 - index;
            outbox.behind = Behind::opened(epochs[other], unread[other]);
            outbox.current = index;
            outbox.epoch = header.epoch;
            outbox.region = (header.region, header.sum);
            (outbox.end, outbox.started, outbox.synced) = (scanned.end, scanned.end, scanned.end);
            outbox.scanned = scanned.reach(header.epoch);
            outbox.held = size;
            outbox.index = scanned.index;
            outbox.index.rows.hold();
            let left = header.left || unread[other];
            if scanned.unread {
                if left {
                    return Err(unrenewed());
                }
                outbox.renew = Renew::Relay;
                // docs/spec/storage/outbox.md, Order
                outbox.durability = Durability::Unsynced {
                    epoch: outbox.epoch,
                };
            } else {
                outbox.reopen(&header, holding, scanned.last, size)?;
                if !header.left && left {
                    outbox.renew = Renew::Mark;
                }
            }
            for (file, shelf) in outbox.retire.iter_mut().enumerate() {
                if !outbox.index.kept.names(file) {
                    *shelf = Shelf::Retired;
                }
            }
            let read = headers
                .iter_mut()
                .find_map(|slot| slot.take_if(|(index, _, _)| *index == other))
                .map(|(_, header, _)| header);
            let found = epochs[other];
            outbox.other =
                outbox.beside(&header, left, (unread[other], found), read, scanned.known)?;
            return Ok(outbox);
        }
        if unread[0] && unread[1] || other && unread.contains(&true) {
            return Err(unrenewed());
        }
        if other {
            return Err(outbox.reformat()?);
        }
        outbox.id = outbox.cipher.id();
        if unread.contains(&true) {
            outbox.other = Other::Left {
                ahead: false,
                rejoin: None,
            };
            outbox.renew = Renew::Record;
        }
        outbox.current = usize::from(unread[0]);
        let other = 1 - outbox.current;
        outbox.behind = Behind::opened(epochs[other], unread[other]);
        Ok(outbox)
    }

    /// docs/spec/storage/outbox.md, Frozen
    fn reformat(&self) -> Result<StorageError, StorageError> {
        for file in self.files.iter().chain(&self.shelves) {
            file.truncate(0).and_then(|()| file.sync()).map_err(io)?;
        }
        Ok(reformatted())
    }

    /// docs/spec/storage/outbox.md, Key; docs/spec/storage/outbox.md, Left
    fn beside(
        &self,
        header: &Header,
        left: bool,
        (unread, found): (bool, Option<u64>),
        read: Option<Header>,
        known: FxHashSet<String>,
    ) -> Result<Other, StorageError> {
        let other = 1 - self.current;
        if left {
            let ahead = unread && !header.left && found.is_none_or(|epoch| epoch > header.epoch);
            let rejoin = if header.left && !unread {
                self.reread(other, read, known)?.map(Box::new)
            } else {
                None
            };
            return Ok(Other::Left { ahead, rejoin });
        }
        let earlier = match found {
            Some(epoch) => epoch > header.epoch,
            None => self.files[other].size().map_err(io)? > 0,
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
            named: 0,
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
            #[cfg(feature = "counters")]
            journal: Journal::Off,
            renew: Renew::Nothing,
            floor,
            region: (0, lsm::Accumulator::new().finish()),
            packer: lsm::Packer::default(),
            packed: Vec::new(),
            piece: Vec::new(),
            pieces: Vec::new(),
            records: Vec::new(),
            scanned: Reach::default(),
            unsure: None,
            #[cfg(feature = "counters")]
            fault: Fault::Sound,
            #[cfg(feature = "counters")]
            sought: std::cell::Cell::new(0),
            #[cfg(feature = "counters")]
            tally: Tally::default(),
        }
    }

    /// docs/spec/storage/outbox.md, Left
    fn reread(
        &self,
        file: usize,
        header: Option<Header>,
        known: FxHashSet<String>,
    ) -> Result<Option<Rejoin>, StorageError> {
        let mut rejoin = Rejoin {
            file,
            form: self.sealing(Place::Calls(self.epoch)),
            index: Index::scanning(),
            known,
        };
        let Some(header) = header else {
            return Ok(Some(rejoin));
        };
        let size = self.files[file].size().map_err(io)?;
        rejoin.form = Seal {
            cipher: Arc::clone(&self.cipher),
            id: header.id,
            place: Place::Calls(header.epoch),
        };
        match scan(&self.files[file], rejoin.form.clone(), &header, size, false)? {
            Scan::Holds(scanned) if !scanned.unread => {
                rejoin.index = scanned.index;
            }
            Scan::Holds(_) | Scan::Unread => return Ok(None),
            Scan::Damaged => {}
        }
        Ok(Some(rejoin))
    }

    /// docs/spec/storage/outbox.md, Left
    pub fn upgrade(&mut self) -> Result<bool, StorageError> {
        if self.renew == Renew::Mark {
            self.mark(true).map_err(aborted)?;
        }
        if self.renew != Renew::Relay {
            self.renew = Renew::Nothing;
            return Ok(false);
        }
        self.rewrite().map_err(aborted)?;
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Left
    fn rewrite(&mut self) -> Result<(), StorageError> {
        self.other = Other::Left {
            ahead: false,
            rejoin: None,
        };
        self.sync()?;
        self.compact()?;
        self.renew = Renew::Nothing;
        self.sync()
    }

    /// docs/spec/storage/outbox.md, Left
    pub(super) fn mark(&mut self, left: bool) -> Result<(), StorageError> {
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            left,
            Shut::Open,
        );
        let file = self.files[self.current].as_ref();
        header.write(file).and_then(|()| file.sync()).map_err(io)?;
        self.shut = Shut::Open;
        if !left {
            self.other = Other::Plain;
        }
        Ok(())
    }

    /// docs/spec/storage/lifecycle.yaml, Shut
    pub(super) fn opened(&mut self) -> Result<(), StorageError> {
        if self.shut == Shut::Open {
            return Ok(());
        }
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            Shut::Open,
        );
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
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            shut,
        );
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
            index.frame((frame.at, frame.length()), frame.payload(), &mut |_| {})?;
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
                #[cfg(feature = "counters")]
                self.sought.set(self.sought.get() + 1);
                rot
            })
            .is_ok()
    }

    pub(super) fn start(&mut self) -> Result<(), StorageError> {
        self.epoch = self.next();
        self.region = (0, lsm::Accumulator::new().finish());
        let header = Header::new(
            &self.cipher,
            self.id,
            self.epoch,
            self.region,
            self.other.left(),
            Shut::Open,
        );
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
