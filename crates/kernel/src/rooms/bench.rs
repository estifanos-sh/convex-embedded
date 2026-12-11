//! The harness's handle on one device's rooms.

use super::{
    Approval, Author, BTreeMap, BTreeSet, CoreEffect, Digest, EmbeddedStore, Era, Home, Member,
    Moved, Outbox, PeersRoom, Reach, Reader, Rooms, Scope, Seated, StorageError,
};
use crate::sealer::Sealer;
use std::sync::Arc;

type Logged<'a> = (Digest, &'a [([u8; 32], u32)], Vec<Digest>);

/// A harness's handle on one device's rooms (docs/spec/sync/peers.yaml, Homes, Dialed): the room
/// the logs seat it in, the homes the book holds, the endpoint's relay, and the effects its dials
/// and streams ask, decoded. Which rows are the room's, and what its frames may write, is the
/// device's own rule (`Sealer::rule`, `Sealer::tables`) over the harness's schema, every id the
/// harness names standing for its hosted id; the rows it reads are the store's.
#[cfg(feature = "counters")]
pub struct Bench {
    rooms: Rooms,
    outbox: Outbox,
    /// docs/spec/sync/peers.yaml, Released
    moved: Moved,
    /// Whether the lane was up as the harness last showed the rooms, as the driver's tick says.
    connected: bool,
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
        let rule = outbox
            .sealer
            .rule(&audience, Box::new(|_: &str, id: &str| Some(id.to_owned())));
        let seated = Seated {
            scope: Scope::Audience { audience },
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
            rule,
        };
        let moved = rooms.stand(store, vec![seated], key, secret, (None, false))?;
        Ok(Self {
            rooms,
            outbox,
            moved,
            connected: true,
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
        self.stood(
            store,
            (audience, root, me, members),
            (key, secret),
            (removed, log, Vec::new()),
        )
    }

    /// docs/spec/sync/peers.yaml, Room
    ///
    /// # Errors
    /// The store's.
    pub fn withheld(
        &mut self,
        store: &Arc<EmbeddedStore>,
        seat: ((String, String), Digest, Author, Vec<Member>),
        keys: (&[u8; 32], &[u8; 32]),
        withheld: Vec<u32>,
    ) -> Result<(), StorageError> {
        self.stood(store, seat, keys, (Vec::new(), Vec::new(), withheld))
    }

    fn stood(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
        (key, secret): (&[u8; 32], &[u8; 32]),
        (removed, log, withheld): (Vec<Digest>, Vec<(Digest, Era)>, Vec<u32>),
    ) -> Result<(), StorageError> {
        let tables = self.outbox.sealer.tables(&audience.0);
        let rule = self
            .outbox
            .sealer
            .rule(&audience, Box::new(|_: &str, id: &str| Some(id.to_owned())));
        let seated = Seated {
            scope: Scope::Audience { audience },
            root,
            me,
            members,
            users: BTreeMap::new(),
            withheld,
            removed,
            log,
            before: Vec::new(),
            read: false,
            deleted: Vec::new(),
            tables,
            rule,
        };
        let moved = self
            .rooms
            .stand(store, vec![seated], key, secret, (None, self.connected))?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Scope
    ///
    /// # Errors
    /// The store's.
    pub fn accounted(
        store: &Arc<EmbeddedStore>,
        schema: &binding::Schema,
        logged: Logged<'_>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<(Self, Option<usize>), StorageError> {
        let mut outbox = Outbox::default();
        outbox.sealer = Sealer::new(Some(schema));
        let mut bench = Self {
            rooms: Rooms::default(),
            outbox,
            moved: Moved::default(),
            connected: true,
        };
        let awaited = bench.account(store, logged, (key, secret))?;
        Ok((bench, awaited))
    }

    /// docs/spec/sync/peers.yaml, Scope
    ///
    /// # Errors
    /// The store's.
    pub fn account(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (root, devices, removed): Logged<'_>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<Option<usize>, StorageError> {
        let approval = Approval::seat(
            root,
            devices,
            key,
            (Vec::new(), removed, false),
            self.outbox.sealer.own(),
        );
        match approval {
            Approval::Approved(seated) => {
                let moved =
                    self.rooms
                        .stand(store, vec![*seated], key, secret, (None, self.connected))?;
                self.moved.join(moved);
                Ok(None)
            }
            Approval::Awaited { length, .. } => {
                let moved =
                    self.rooms
                        .stand(store, Vec::new(), key, secret, (None, self.connected))?;
                self.moved.join(moved);
                Ok(Some(length))
            }
        }
    }

    /// The logs seat this device in no room now.
    ///
    /// # Errors
    /// The store's.
    pub fn unseated(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<Vec<(String, String)>, StorageError> {
        let moved = self
            .rooms
            .stand(store, Vec::new(), key, secret, (None, self.connected))?;
        self.moved.join(moved);
        Ok(std::mem::take(&mut self.moved.rows))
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
        !self.moved.is_empty()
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
        let rooms = &mut self.rooms;
        let moved = store
            .rooms()
            .event(|event| rooms.projected(event, (push, written), replica))?;
        self.moved.join(moved);
        Ok(())
    }

    /// The commit of `push` rolled back after its rooms' events lent their orders to it, as a
    /// run's commit that fails past its frames does (docs/spec/storage/durability.md, Savepoint).
    pub fn rolled(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: [u8; 16],
    ) {
        let rooms = &mut self.rooms;
        let rolled = store.rooms().event(|event| {
            drop(rooms.projected(event, (push, written), replica)?);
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
        let moved = self.rooms.settled(principal, mutation_id, rejected);
        self.moved.join(moved);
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
        if self.connected && !online {
            let moved = self.rooms.down(store)?;
            self.moved.join(moved);
        }
        self.connected = online;
        Ok(std::mem::take(&mut self.moved).rows)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn landed(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let moved = self.rooms.landed(store, table, row)?;
        self.moved.join(moved);
        Ok(())
    }

    /// Bytes of the room stream `channel` on `link`.
    pub fn received(&mut self, link: u32, channel: u32, bytes: &[u8]) {
        let moved = self.rooms.received(link, channel, bytes);
        self.moved.join(moved);
    }

    /// An answer's room units (`Answer.rooms`), as the core lands them at a turn's end over the
    /// rows `store` holds.
    ///
    /// # Errors
    /// The store's.
    pub fn land(&mut self, store: &EmbeddedStore, units: &[u8]) -> Result<(), StorageError> {
        let moved = self
            .rooms
            .land(units, &|table, row| super::stored(store, table, row))?;
        self.moved.join(moved);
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
            .links
            .values()
            .flat_map(|link| link.channels.values())
            .map(|channel| match channel {
                super::Channel::Parked { bytes, .. } => bytes.len(),
                super::Channel::Unnamed(_) | super::Channel::Carried(_) => 0,
            })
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

    /// The endpoint answered a dial of `key`: the link it began, or none.
    pub fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        self.rooms.dialed(key, link);
    }

    /// `link` ended, `ended` its endpoint's name for why.
    pub fn unlinked(&mut self, link: u32, ended: &str) {
        self.rooms.unlinked(link, ended);
    }

    /// A room stream on `link` came up.
    pub fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        let moved = self.rooms.streamed(link, stream, opened);
        self.moved.join(moved);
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
        let moved = self.rooms.drain(store, endpoint, &mut self.outbox)?;
        self.moved.join(moved);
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
