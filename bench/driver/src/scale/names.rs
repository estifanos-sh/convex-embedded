//! A driver beside the name table a core lends it each turn (docs/spec/sync/remote.yaml, Turn;
//! docs/spec/sync/pages.yaml, Fingerprint): the bench drives the driver without a core.

use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use remote::{Card, Carry, Input, KeyringAppend, KeyringReads, Operations, RemoteDriver, Turn};
use storage::{Name, Namer};

/// The rows the driver's held prints name, each with the count of prints naming it.
#[derive(Default)]
pub struct Names {
    tables: Vec<Arc<str>>,
    numbers: HashMap<Arc<str>, u32>,
    rows: Vec<Option<(Arc<str>, u32)>>,
    free: Vec<u32>,
    /// The releases that found no name to release.
    pub misnamed: u64,
}

impl Names {
    /// The rows some held print names.
    #[must_use]
    pub fn live(&self) -> usize {
        self.numbers.len()
    }
}

impl Namer for Names {
    fn name(&mut self, table: &str, id: &Arc<str>) -> Name {
        let table = self
            .tables
            .iter()
            .position(|held| &**held == table)
            .unwrap_or_else(|| {
                self.tables.push(Arc::from(table));
                self.tables.len() - 1
            });
        let record = if let Some(record) = self.numbers.get(id) {
            *record
        } else {
            let record = self.free.pop().unwrap_or_else(|| {
                self.rows.push(None);
                u32::try_from(self.rows.len() - 1).unwrap_or(u32::MAX)
            });
            if let Some(slot) = self.rows.get_mut(record as usize) {
                *slot = Some((Arc::clone(id), 0));
            }
            self.numbers.insert(Arc::clone(id), record);
            record
        };
        let name = Name {
            table: u32::try_from(table).unwrap_or(u32::MAX),
            record,
        };
        self.rename(name);
        name
    }

    fn rename(&mut self, name: Name) {
        if let Some(Some((_, count))) = self.rows.get_mut(name.record as usize) {
            *count += 1;
        }
    }

    fn unname(&mut self, name: Name) {
        let Some(slot) = self.rows.get_mut(name.record as usize) else {
            self.misnamed += 1;
            return;
        };
        match slot {
            Some((_, count)) if *count > 1 => *count -= 1,
            Some((id, _)) => {
                self.numbers.remove(&**id);
                *slot = None;
                self.free.push(name.record);
            }
            None => self.misnamed += 1,
        }
    }

    fn table(&self, name: Name) -> Option<&Arc<str>> {
        self.tables.get(name.table as usize)
    }

    fn id(&self, name: Name) -> Option<&Arc<str>> {
        self.rows
            .get(name.record as usize)?
            .as_ref()
            .map(|(id, _)| id)
    }
}

/// A driver, its store, whose asked fences end in the turn that asked them as a host that syncs
/// inline ends them (docs/spec/storage/durability.md, Asked, Sent), and the names it is lent each
/// turn.
pub struct Driven {
    driver: RemoteDriver,
    store: Arc<storage::EmbeddedStore>,
    pub names: Names,
}

impl Driven {
    #[must_use]
    pub fn new(driver: RemoteDriver, store: Arc<storage::EmbeddedStore>) -> Self {
        Self {
            driver,
            store,
            names: Names::default(),
        }
    }

    /// The driver and the turn it is lent at `now`.
    fn turn(&mut self, now: value::Time) -> (&mut RemoteDriver, Turn<'_>) {
        (
            &mut self.driver,
            Turn {
                now,
                names: &mut self.names,
            },
        )
    }

    /// The fences the turn asked, synced and taken, each push waiting on one sent.
    fn synced(&mut self, now: value::Time) {
        while let Some(fence) = self.store.fence_hand() {
            fence.sync();
            if self.store.fence_take().is_err() {
                return;
            }
            if self.driver.syncing() {
                let (driver, turn) = self.turn(now);
                driver.due(turn);
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Unreturned: the digests of the hosted rows each read's latest run
    /// read and did not return, as the kernel hands them.
    pub fn asked(
        &mut self,
        now: value::Time,
        asked: Vec<(Arc<remote::RemoteSubscription>, value::Digest)>,
    ) {
        let (driver, turn) = self.turn(now);
        driver.asked(turn, asked);
    }

    pub fn input(&mut self, now: value::Time, input: Input<'_>) {
        let (driver, turn) = self.turn(now);
        driver.input(turn, input);
        self.synced(now);
    }

    pub fn due(&mut self, now: value::Time) {
        let (driver, turn) = self.turn(now);
        driver.due(turn);
        self.synced(now);
    }

    /// The step a failed read interrupted, taken up again as the kernel does.
    pub fn resume(&mut self, now: value::Time) {
        let (driver, turn) = self.turn(now);
        driver.resume(turn);
        self.synced(now);
    }

    pub fn list(&mut self, now: value::Time, listing: Option<&Card>) {
        let (driver, turn) = self.turn(now);
        driver.list(turn, listing);
        self.synced(now);
    }

    pub fn keyrings(
        &mut self,
        now: value::Time,
        reads: KeyringReads,
        appends: Vec<KeyringAppend>,
        reloaded: bool,
    ) {
        let (driver, turn) = self.turn(now);
        driver.keyrings(turn, reads, appends, reloaded);
        self.synced(now);
    }

    pub fn carry(&mut self, now: value::Time, records: Vec<Carry>) {
        let (driver, turn) = self.turn(now);
        driver.carry(turn, records);
        self.synced(now);
    }

    pub fn rooms(&mut self) -> Vec<(String, String, Vec<u8>)> {
        self.driver.rooms()
    }

    pub fn unprint(&mut self, now: value::Time, unprinted: &[(String, [u8; 8])]) {
        let (driver, turn) = self.turn(now);
        driver.unprint(turn, unprinted);
        self.synced(now);
    }

    pub fn discard(&mut self, page_id: &str) -> remote::RemoteResult<()> {
        self.driver.discard(&mut self.names, page_id)
    }

    #[must_use]
    pub fn retire(mut self) -> Operations {
        self.driver.retire(&mut self.names)
    }

    /// The names left once the driver retired.
    #[must_use]
    pub fn released(mut self) -> usize {
        drop(self.driver.retire(&mut self.names));
        self.names.live()
    }
}

impl Deref for Driven {
    type Target = RemoteDriver;

    fn deref(&self) -> &RemoteDriver {
        &self.driver
    }
}

impl DerefMut for Driven {
    fn deref_mut(&mut self) -> &mut RemoteDriver {
        &mut self.driver
    }
}
