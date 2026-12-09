//! The harness's handle on one device's rooms.

use super::{
    Author, BTreeMap, BTreeSet, CoreEffect, Digest, EmbeddedStore, Era, Home, Member, Outbox,
    PeersRoom, Reach, Reader, Rooms, Seated, StorageError, Value,
};
use crate::sealer::Sealer;
use std::sync::Arc;

/// A harness's handle on one device's rooms (docs/spec/sync/peers.yaml, Homes, Dialed): the room
/// the logs seat it in, the homes the book holds, the endpoint's relay, and the effects its dials
/// and streams ask, decoded. Which rows are the room's, and what its frames may write, is the
/// device's own rule (`Sealer::owns`, `Sealer::tables`) over the harness's schema, every id the
/// harness names standing for its hosted id.
#[cfg(feature = "counters")]
pub struct Bench {
    rooms: Rooms,
    outbox: Outbox,
    /// The rows the harness's store holds, by table and hosted id.
    rows: BTreeMap<(String, String), Value>,
    /// docs/spec/sync/peers.yaml, Ranked
    units: Vec<Vec<u8>>,
}

#[cfg(feature = "counters")]
impl Bench {
    /// The room of the audience row `audience` under its keyring `root`, seating `me` among
    /// `members`, at the device whose key is `key` and seed `secret`, under `schema`.
    ///
    /// # Errors
    /// The store's.
    pub fn open(
        store: &Arc<EmbeddedStore>,
        schema: &binding::Schema,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        key: &[u8; 32],
        secret: &[u8; 32],
    ) -> Result<Self, StorageError> {
        Self::logged(
            store,
            schema,
            (audience, root, me, members),
            (key, secret),
            (Vec::new(), false),
        )
    }

    /// [`Self::open`], the room's audience logs `logs` as the keys verified them, each root's
    /// chain digest and era at each length from 0, oldest root first and the newest last, `read`
    /// through the deployment's answer or not (docs/spec/sync/peers.yaml, Room;
    /// docs/spec/sync/keys.yaml, Succeeded).
    ///
    /// # Errors
    /// The store's.
    pub fn logged(
        store: &Arc<EmbeddedStore>,
        schema: &binding::Schema,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        (key, secret): (&[u8; 32], &[u8; 32]),
        (mut logs, read): (Vec<Vec<(Digest, Era)>>, bool),
    ) -> Result<Self, StorageError> {
        let mut rooms = Rooms::default();
        let mut outbox = Outbox::default();
        outbox.sealer = Sealer::new(Some(schema));
        let log = logs.pop().unwrap_or_default();
        let tables = outbox.sealer.tables(&audience.0);
        let seated = Seated {
            audience,
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld: Vec::new(),
            removed: Vec::new(),
            log,
            before: logs,
            read,
            deleted: Vec::new(),
            tables,
        };
        rooms.stand(store, vec![seated], key, secret, None)?;
        Ok(Self {
            rooms,
            outbox,
            rows: BTreeMap::new(),
            units: Vec::new(),
        })
    }

    /// The room seated again on the logs' root `root` (a successor where it differs), `me` among
    /// `members`, the logs ordering the `Remove` of each account root of `removed`, as a turn's
    /// end stands the rooms.
    ///
    /// # Errors
    /// The store's.
    pub fn seated(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        (key, secret): (&[u8; 32], &[u8; 32]),
        removed: Vec<Digest>,
    ) -> Result<(), StorageError> {
        self.grown(
            store,
            (audience, root, me, members),
            (key, secret),
            (removed, Vec::new()),
        )
    }

    /// [`Self::seated`], the room's newest audience log as the keys verified it now, `log`.
    ///
    /// # Errors
    /// The store's.
    pub fn grown(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        (key, secret): (&[u8; 32], &[u8; 32]),
        (removed, log): (Vec<Digest>, Vec<(Digest, Era)>),
    ) -> Result<(), StorageError> {
        let tables = self.outbox.sealer.tables(&audience.0);
        let seated = Seated {
            audience,
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld: Vec::new(),
            removed,
            log,
            before: Vec::new(),
            read: false,
            deleted: Vec::new(),
            tables,
        };
        self.rooms.stand(store, vec![seated], key, secret, None)
    }

    /// The logs seat this device in no room now.
    ///
    /// # Errors
    /// The store's.
    pub fn unseated(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<(), StorageError> {
        self.rooms.stand(store, Vec::new(), key, secret, None)
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear: `client.clear()`, as the core runs it: the rooms
    /// close and the store lets go of the partition, each room's own last header kept.
    ///
    /// # Errors
    /// The store's.
    pub fn cleared(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let anchors = self.rooms.clear();
        store.identity().clear(&anchors)
    }

    /// Whether a render is owed, which the turn's end answers with another turn.
    #[must_use]
    pub fn owes(&self) -> bool {
        self.rooms.owes()
    }

    /// The commit of `push`, whose run wrote `written`, written by the replica `replica`.
    ///
    /// # Errors
    /// The store's.
    pub fn committed(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: [u8; 16],
    ) -> Result<(), StorageError> {
        let (sealer, rooms) = (&self.outbox.sealer, &mut self.rooms);
        store.rooms().event(|event| {
            rooms.projected(
                event,
                (push, written),
                replica,
                &|audience, table, row, value| {
                    sealer.owns(audience, (table, row, value), &|_, id| Some(id.to_owned()))
                },
            )
        })
    }

    /// The commit of `push` rolled back after its rooms' events lent their orders to it, as a
    /// run's commit that fails past its frames does (docs/spec/storage/durability.md, Savepoint).
    pub fn rolled(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: [u8; 16],
    ) {
        let (sealer, rooms) = (&self.outbox.sealer, &mut self.rooms);
        let rolled = store.rooms().event(|event| {
            rooms.projected(
                event,
                (push, written),
                replica,
                &|audience, table, row, value| {
                    sealer.owns(audience, (table, row, value), &|_, id| Some(id.to_owned()))
                },
            )?;
            Err::<(), _>(rolled())
        });
        drop(rolled);
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment decided the record `mutation_id`, whose
    /// room frames project `principal`.
    pub fn settled(
        &mut self,
        principal: remote::link::room::Principal,
        mutation_id: &str,
        rejected: bool,
    ) {
        self.rooms.settled(principal, mutation_id, rejected);
    }

    /// docs/spec/sync/peers.yaml, Released, Projected: each room's renders that moved, written
    /// into the rows of `store` the room's rule answers are the room's; the rows that moved.
    ///
    /// # Errors
    /// The store's.
    pub fn show(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let sealer = &self.outbox.sealer;
        self.rooms
            .show(store, online, &|audience, table, row, value| {
                sealer.owns(audience, (table, row, value), &|_, id| Some(id.to_owned()))
            })
    }

    /// Bytes of the room stream `channel` on `link`.
    pub fn received(&mut self, link: u32, channel: u32, bytes: &[u8]) {
        self.rooms.received(link, channel, bytes);
    }

    /// An answer's room units (`Answer.rooms`), as the core lands them.
    ///
    /// # Errors
    /// The store's.
    pub fn land(&mut self, units: &[u8]) -> Result<(), StorageError> {
        let unheld = remote::link::room::units(units).is_ok_and(|rows| {
            rows.iter()
                .any(|(table, row, _)| !self.rows.contains_key(&(table.clone(), row.clone())))
        });
        if unheld {
            self.units.push(units.to_vec());
        }
        self.landed(units)
    }

    fn landed(&mut self, units: &[u8]) -> Result<(), StorageError> {
        let (rows, sealer) = (&self.rows, &self.outbox.sealer);
        self.rooms.land(
            units,
            &|table, row| Ok(rows.get(&(table.to_owned(), row.to_owned())).cloned()),
            &|audience, table, row, value| {
                sealer.owns(audience, (table, row, value), &|_, id| Some(id.to_owned()))
            },
        )
    }

    /// The row `(table, row)` lands in the store as `value`, as a page's answer writes it.
    ///
    /// # Errors
    /// The store's.
    pub fn write(&mut self, table: &str, row: &str, value: Value) -> Result<(), StorageError> {
        self.rows.insert((table.to_owned(), row.to_owned()), value);
        for units in std::mem::take(&mut self.units) {
            self.landed(&units)?;
            self.units.push(units);
        }
        Ok(())
    }

    /// Whether a room shows a placed write standing at the cell `(table, row, field)`.
    #[must_use]
    pub fn shows(&mut self, table: &str, row: &str, field: &str) -> bool {
        self.rooms.held.values_mut().any(|room| {
            room.stream
                .render(table, row, field)
                .is_some_and(|rendered| rendered.standing.is_some())
        })
    }

    /// One event of every room fails, its order dropped.
    pub fn fail(&mut self) {
        for room in self.rooms.held.values_mut() {
            room.stream.fail();
        }
    }

    /// Frames the rooms hold that wait for their audience log to reach their anchor.
    #[must_use]
    pub fn waits(&self) -> usize {
        self.rooms
            .held
            .values()
            .map(|room| room.stream.room(super::Order::waits).unwrap_or_default())
            .sum()
    }

    /// The bytes the parked streams hold.
    #[must_use]
    pub fn parked(&self) -> usize {
        self.rooms
            .parked
            .values()
            .map(|(_, bytes)| bytes.len())
            .sum()
    }

    /// The asks the driver subscribes to.
    #[must_use]
    pub fn asks(&self) -> &[Home] {
        self.rooms.asks()
    }

    /// The book's homes moved: read again, as a directory answer's turn does.
    ///
    /// # Errors
    /// The store's.
    pub fn rehome(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.rooms.rehome(store)
    }

    /// The endpoint opened, or a link ended.
    pub const fn reach(&mut self) {
        self.rooms.reach();
    }

    /// The link to `key` came up.
    pub fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        self.rooms.linked(link, key, dialed);
    }

    /// A room stream on `link` came up.
    pub fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        self.rooms.streamed(link, stream, opened);
    }

    /// The turn's end with the endpoint as `endpoint` stands: the effects
    /// the rooms released, each the loop answers decoded.
    ///
    /// # Errors
    /// The store's, or effects that do not decode.
    pub fn turn(
        &mut self,
        store: &EmbeddedStore,
        endpoint: Reach<'_>,
    ) -> Result<Vec<CoreEffect>, StorageError> {
        self.rooms
            .drain(store, endpoint, &BTreeMap::new(), &mut self.outbox)?;
        let released = self.outbox.release();
        let mut input = Reader::new(&released);
        let mut effects = Vec::new();
        while !input.rest().is_empty() {
            match CoreEffect::peek(&mut input) {
                Ok(Ok(effect)) => effects.push(effect),
                Ok(Err(_)) => {}
                Err(refusal) => return Err(undecoded(&refusal)),
            }
        }
        Ok(effects)
    }

    /// Dials the streams asked that no link or address could carry.
    #[must_use]
    pub const fn unsent(&self) -> u64 {
        self.rooms.unsent
    }

    /// The account rooted at `root` is the user `user`, as its keyring names it.
    pub fn user(&mut self, root: Digest, user: &str) {
        self.rooms.reported = None;
        for room in self.rooms.held.values_mut() {
            room.users.insert(root, user.to_owned());
        }
    }

    /// docs/spec/sync/peers.yaml, Observed: the rooms as the `peers` report names them.
    #[must_use]
    pub fn rooms(&mut self) -> Vec<PeersRoom> {
        self.rooms.reported().rooms.clone()
    }

    /// docs/spec/sync/keys.yaml, Leave: the devices of this device's account the rooms' proofs
    /// convict, which each turn hands the keys to remove.
    #[must_use]
    pub fn convicted(&mut self) -> BTreeSet<[u8; 32]> {
        self.rooms.reported().convicted.clone()
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign cells the rooms' own records claim.
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.rooms
            .held
            .values()
            .map(|room| room.stream.claimants())
            .sum()
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded(refusal: &value::Refusal) -> StorageError {
    StorageError::Invariant(refusal.to_string())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn rolled() -> StorageError {
    StorageError::Invariant("a commit rolled back as the bench asked".to_owned())
}
