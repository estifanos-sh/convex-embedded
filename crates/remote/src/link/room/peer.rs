//! docs/spec/sync/peers.yaml, Link, Fingers, Observed

use std::collections::{BTreeMap, BTreeSet};

use storage::Owed;

use super::{Author, Out, Packet, Route, Stream};
use crate::link::tree::Key;

/// docs/spec/sync/peers.yaml, Room
pub(super) type Ahead = (u32, u32, Author, u32);

/// docs/spec/sync/peers.yaml, Link, Room
#[derive(Clone, Copy)]
pub(super) enum Greeted {
    Unopened,
    Awaited,
    Held { log: (u32, u32), first: u32 },
}

/// docs/spec/sync/peers.yaml, Fingers
#[derive(Default)]
pub(super) enum Heads<Q> {
    #[default]
    Idle,
    Unacked(Q),
}

pub(super) struct Peer {
    pub(super) author: Author,
    pub(super) greeted: Greeted,
    /// docs/spec/sync/peers.yaml, Link
    pub(super) vector: BTreeMap<Author, u32>,
    pub(super) takes: BTreeSet<Author>,
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) proved: BTreeMap<Author, u32>,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) ahead: BTreeSet<Ahead>,
    pub(super) heads: Heads<BTreeMap<u64, u32>>,
    /// docs/spec/sync/peers.yaml, Carried
    pub(super) lane: bool,
    pub(super) inbound: Owed<Packet>,
}

impl Peer {
    fn new(author: Author) -> Self {
        Self {
            author,
            greeted: Greeted::Unopened,
            vector: BTreeMap::new(),
            takes: BTreeSet::new(),
            proved: BTreeMap::new(),
            ahead: BTreeSet::new(),
            heads: Heads::Idle,
            lane: false,
            inbound: Owed::Fresh(Packet::default()),
        }
    }
}

impl Stream {
    /// docs/spec/sync/peers.yaml, Link, Gated
    pub fn join(&mut self, link: u32, key: &Key) {
        match self.members.author(key) {
            Some(author) => {
                self.links.insert(link, Peer::new(author));
            }
            None => self.out.push(Out::Refuse { link }),
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn unlinked(&mut self, link: u32) {
        self.links.remove(&link);
        self.custody.unhand(link);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn dial(&mut self) {
        let linked: BTreeSet<Author> = self.links.values().map(|peer| peer.author).collect();
        let convicted: BTreeSet<Author> = self
            .room(|room| room.convicted().collect())
            .unwrap_or_default();
        for key in self.overlay.links(&self.key) {
            if self
                .members
                .author(&key)
                .is_some_and(|author| !linked.contains(&author) && !convicted.contains(&author))
            {
                self.out.push(Out::Dial { key });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .authors()
            .filter_map(|author| Some((*author, *self.routes.get(&author.packed())?)))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn removals(&self) -> Vec<(u32, u32)> {
        self.room(|room| {
            let carried: Vec<[u8; 32]> = room
                .vector()
                .into_iter()
                .filter_map(|(author, past)| room.header(author, past.saturating_sub(1)))
                .flat_map(|(header, _)| header.deletes.iter().copied())
                .collect();
            room.deletes()
                .map(|(digest, account, _)| {
                    let holders = carried.iter().filter(|held| *held == digest).count();
                    (account, u32::try_from(holders).unwrap_or(u32::MAX))
                })
                .collect()
        })
        .unwrap_or_default()
    }
}
