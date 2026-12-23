//! docs/spec/runtime/dispatch.yaml, Harness

use super::{
    Approval, Author, BTreeMap, BTreeSet, CoreEffect, Digest, EmbeddedStore, Era, Home, Member,
    Moved, Outbox, PeersRoom, Place, Reach, Reader, Rooms, Scope, Seated, Seats, StorageError,
};
use crate::sealer::Sealer;
use std::sync::Arc;

type Logged<'a> = (Digest, &'a [([u8; 32], u32)], Vec<Digest>);

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Homes, Dialed
#[cfg(feature = "counters")]
pub struct Bench {
    rooms: Rooms,
    outbox: Outbox,
    /// docs/spec/sync/peers.yaml, Released
    moved: Moved,
    /// docs/spec/runtime/dispatch.yaml, Harness
    connected: bool,
}

#[cfg(feature = "counters")]
impl Bench {
    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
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

    /// docs/spec/sync/peers.yaml, Room; docs/spec/sync/keys.yaml, Succeeded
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
        rooms.audiences = outbox.sealer.declared();
        let log = logs.pop().unwrap_or_default();
        let seated = seat(
            &outbox.sealer,
            (audience, root, me, members),
            (Vec::new(), log, Vec::new()),
            (logs, read),
        );
        let moved = crate::broken::stepped(store, |step| {
            rooms.stand((store, step), one(seated), Some((key, secret)), None)
        })?;
        Ok(Self {
            rooms,
            outbox,
            moved,
            connected: true,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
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

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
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
        let seated = seat(
            &self.outbox.sealer,
            (audience, root, me, members),
            (removed, log, withheld),
            (Vec::new(), false),
        );
        let moved = crate::broken::stepped(store, |step| {
            self.rooms.stand(
                (store, step),
                one(seated),
                Some((key, secret)),
                self.covers(),
            )
        })?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released
    fn covers(&self) -> Option<&'static dyn storage::room::Covers> {
        self.connected.then_some(&Unpaged)
    }

    /// docs/spec/sync/sealer.yaml, Declared; docs/spec/sync/keys.yaml, Observed
    pub fn keys(&mut self, store: &EmbeddedStore) -> binding::KeysState {
        self.outbox.sealer.report(store).state
    }

    /// docs/spec/sync/peers.yaml, Scope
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
        bench.rooms.audiences = bench.outbox.sealer.declared();
        let awaited = bench.account(store, logged, (key, secret))?;
        Ok((bench, awaited))
    }

    /// docs/spec/sync/peers.yaml, Scope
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
                let moved = crate::broken::stepped(store, |step| {
                    self.rooms.stand(
                        (store, step),
                        one(*seated),
                        Some((key, secret)),
                        self.covers(),
                    )
                })?;
                self.moved.join(moved);
                Ok(None)
            }
            Approval::Awaited { length, .. } => {
                self.seatless(store, (key, secret))?;
                Ok(Some(length))
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
    pub fn unseated(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<Vec<(String, String)>, StorageError> {
        self.seatless(store, (key, secret))?;
        Ok(std::mem::take(&mut self.moved.rows))
    }

    fn seatless(
        &mut self,
        store: &Arc<EmbeddedStore>,
        (key, secret): (&[u8; 32], &[u8; 32]),
    ) -> Result<(), StorageError> {
        let moved = crate::broken::stepped(store, |step| {
            self.rooms.stand(
                (store, step),
                Seats::Whole(BTreeMap::new()),
                Some((key, secret)),
                self.covers(),
            )
        })?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub fn cleared(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let anchors = self.rooms.clear();
        store.identity().clear(&anchors)
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Keyrings
    pub fn keyed(
        &mut self,
        store: &Arc<EmbeddedStore>,
        seed: &[u8; 32],
        user: &str,
    ) -> Result<(), String> {
        let seed = seal::Seed::take(seed.to_vec()).ok_or("a seed of 32 bytes")?;
        self.outbox.sealer.hold(store, &seed, user)
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Keyrings
    pub fn keyrings(&mut self, store: &EmbeddedStore, drawn: [u8; 32]) -> Result<(), StorageError> {
        let (rooms, outbox) = (&mut self.rooms, &mut self.outbox);
        let (_, moved) = crate::broken::stepped(store, |step| {
            rooms.keyrings(step, &mut seal::Entropy::new(drawn), outbox)
        })?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn owes(&self) -> bool {
        !self.moved.is_empty()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Ranked
    pub fn committed(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: storage::Replica,
    ) -> Result<(), StorageError> {
        let rooms = &mut self.rooms;
        let (moved, landing) = store
            .rooms()
            .event(|event| rooms.projected(event, (push, written), replica, false))?;
        rooms.publish(landing);
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn rolled(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: storage::Replica,
    ) {
        let rooms = &mut self.rooms;
        let rolled = store.rooms().event(|event| {
            drop(rooms.projected(event, (push, written), replica, false)?);
            Err::<(), _>(rolled())
        });
        drop(rolled);
    }

    /// docs/spec/sync/peers.yaml, Released
    #[expect(
        clippy::expect_used,
        reason = "docs/spec/runtime/dispatch.yaml, Harness"
    )]
    pub fn settled(
        &mut self,
        store: &EmbeddedStore,
        principal: remote::link::room::Principal,
        mutation_id: &str,
        rejected: bool,
    ) {
        let rooms = &mut self.rooms;
        let moved = crate::broken::stepped(store, |step| {
            rooms.settled(step, principal, (mutation_id, rejected), None)
        })
        .expect("settle room frame");
        self.moved.join(moved);
    }

    /// docs/spec/sync/peers.yaml, Released, Projected
    pub fn show(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
    ) -> Result<Vec<(String, String)>, StorageError> {
        if self.connected && !online {
            let moved = crate::broken::stepped(store, |step| self.rooms.down(step))?;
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
        let rows = [(table.to_owned(), row.to_owned())];
        let moved = crate::broken::stepped(store, |step| self.rooms.landed(step, &rows))?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
    #[expect(
        clippy::expect_used,
        reason = "docs/spec/runtime/dispatch.yaml, Harness"
    )]
    pub fn received(&mut self, link: u32, channel: u32, bytes: &[u8]) {
        let moved = self.rooms.received(link, channel, bytes);
        self.moved.join(moved);
        self.read().expect("read incoming room bytes");
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Released
    pub fn land(
        &mut self,
        store: &EmbeddedStore,
        units: &[(String, String, Vec<u8>)],
    ) -> Result<(), StorageError> {
        let moved = crate::broken::stepped(store, |step| self.rooms.land(step, units))?;
        self.moved.join(moved);
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "docs/spec/runtime/dispatch.yaml, Harness"
    )]
    pub fn shows(&mut self, table: &str, row: &str, field: &str) -> bool {
        self.rooms
            .held
            .lend_all()
            .map(|(_, room)| room)
            .any(|room| {
                room.stream
                    .render(table, row, field)
                    .expect("render room")
                    .is_some_and(|rendered| rendered.standing.is_some())
            })
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/storage/durability.md, Savepoint
    pub fn fail(&mut self) -> Result<(), StorageError> {
        for room in self.rooms.held.lend_all().map(|(_, room)| room) {
            room.stream.fail()?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn waits(&self) -> usize {
        self.rooms
            .held
            .values()
            .map(|room| room.stream.room(super::Order::waits).unwrap_or_default())
            .sum()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Bounded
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

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Homes
    #[must_use]
    pub fn asks(&mut self) -> Vec<Home> {
        self.rooms.asks()
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Homes
    pub fn rehome(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        crate::broken::stepped(store, |step| self.rooms.rehome(step))
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Dialed
    pub const fn reach(&mut self) {
        self.rooms.reach();
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Dialed
    pub fn linked(&mut self, link: u32, key: [u8; 32], dialed: bool) {
        self.rooms.linked(link, key, dialed);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Dialed
    pub fn dialed(&mut self, key: &[u8; 32], link: Option<u32>) {
        self.rooms.dialed(key, link);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Dialed
    pub fn unlinked(&mut self, link: u32, ended: &str) {
        self.rooms.unlinked(link, ended);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Connection
    pub fn closed(&mut self) {
        self.rooms.closed();
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
    pub fn streamed(&mut self, link: u32, stream: Option<u32>, opened: bool) {
        let moved = self.rooms.streamed(link, stream, opened);
        self.moved.join(moved);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
    pub fn turn(
        &mut self,
        store: &EmbeddedStore,
        endpoint: Reach<'_>,
    ) -> Result<Vec<CoreEffect>, StorageError> {
        self.read()?;
        let (rooms, outbox) = (&mut self.rooms, &mut self.outbox);
        let moved = crate::broken::stepped(store, |step| rooms.drain(step, endpoint, outbox))?;
        self.moved.join(moved);
        // docs/spec/storage/durability.md, Asked
        if let Some(fence) = store.fence_hand() {
            fence.sync();
            store.fence_take()?;
        }
        self.outbox.fenced(store.fences());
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

    fn read(&mut self) -> Result<(), StorageError> {
        let pending: Vec<(Scope, Vec<u32>)> = self
            .rooms
            .held
            .iter()
            .map(|(scope, room)| (scope.clone(), room.stream.pending().collect()))
            .filter(|(_, links): &(Scope, Vec<u32>)| !links.is_empty())
            .collect();
        for (scope, links) in pending {
            let Some(room) = self.rooms.held.lend(&scope) else {
                continue;
            };
            for link in links {
                self.moved.join(room.stream.bytes(link, &[])?);
            }
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Dialed
    #[must_use]
    pub const fn unsent(&self) -> u64 {
        self.rooms.unsent
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Observed
    pub fn user(&mut self, root: Digest, user: &str) {
        for room in self.rooms.held.lend_all().map(|(_, room)| room) {
            room.users.insert(root, user.to_owned());
        }
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn rooms(&mut self) -> Vec<PeersRoom> {
        let (_, parts) = self.rooms.reported();
        parts.filter_map(|part| part.room.clone()).collect()
    }

    /// docs/spec/sync/keys.yaml, Leave
    #[must_use]
    pub fn convicted(&mut self) -> BTreeSet<[u8; 32]> {
        self.rooms.convicts()
    }

    /// docs/spec/sync/peers.yaml, Superseded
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

/// docs/spec/sync/peers.yaml, Room
fn one(seated: Seated) -> Seats {
    let place = match &seated.scope {
        Scope::Account { .. } => Place::Account,
        Scope::Audience { audience } => Place::Audience(audience.clone()),
    };
    Seats::Whole(BTreeMap::from([(place, seated)]))
}

/// docs/spec/sync/peers.yaml, Room
#[cfg(feature = "counters")]
fn seat(
    sealer: &Sealer,
    (audience, root, me, members): ((String, String), Digest, Author, Vec<Member>),
    (removed, log, withheld): (Vec<Digest>, Vec<(Digest, Era)>, Vec<u32>),
    (before, read): (Vec<Vec<(Digest, Era)>>, bool),
) -> Seated {
    let tables = sealer.tables(&audience.0);
    let rule = sealer.rule(
        &audience,
        Box::new(|_: &remote::link::room::Resolve<'_>, _: &str, id: &str| Ok(Some(id.to_owned()))),
    );
    Seated {
        scope: Scope::Audience { audience },
        root,
        me,
        members,
        users: BTreeMap::new(),
        withheld,
        removed,
        log,
        before,
        read,
        deleted: Vec::new(),
        tables,
        rule,
    }
}

/// docs/spec/sync/peers.yaml, Released
struct Unpaged;

impl storage::room::Covers for Unpaged {
    fn covers(&self, _: &str) -> bool {
        false
    }
}
