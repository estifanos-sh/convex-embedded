//! docs/spec/sync/peers.yaml, Link, Fingers, Observed

use std::collections::{BTreeMap, BTreeSet};

use storage::Owed;

use super::{Author, Out, Packet, Route, Stream};
use crate::link::Key;
use crate::link::fingers::Node;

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
    /// docs/spec/sync/peers.yaml, Link, Seated
    pub fn join(&mut self, link: u32, author: Author) {
        self.links.insert(link, Peer::new(author));
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn unlinked(&mut self, link: u32) {
        self.links.remove(&link);
        self.custody.unhand(link);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub fn dial(&mut self) {
        let convicted: BTreeSet<Node> = self
            .room(|room| room.convicted().collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|author| self.node(author))
            .collect();
        let linked: BTreeSet<&Key> = self
            .links
            .values()
            .filter_map(|peer| self.members.key(peer.author))
            .chain([&self.key])
            .collect();
        let nodes = self
            .me()
            .and_then(|me| self.node(me))
            .map_or_else(Vec::new, |own| self.overlay.links(&own));
        for node in nodes {
            if !linked.contains(&node.1) && !convicted.contains(&node) {
                self.out.push(Out::Dial { key: node.1 });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Seated
    fn node(&self, author: Author) -> Option<Node> {
        Some((
            *self.members.root(author.account)?,
            *self.members.key(author)?,
        ))
    }

    /// docs/spec/sync/peers.yaml, Observed
    #[must_use]
    pub fn routes(&self) -> Vec<(Author, Route)> {
        self.members
            .authors()
            .filter_map(|author| Some((*author, *self.routes.get(&author.packed())?)))
            .collect()
    }
}
