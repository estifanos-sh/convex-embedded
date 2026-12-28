//! docs/spec/storage/end.md, Failed; docs/spec/sync/peers.yaml, Forked

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use storage::push::Push;

use super::changes::Changes;
use super::members::Members;
use super::peer::{Ahead, Greeted, Heads, Peer};
use super::verdicts::Rejection;
use super::{Author, Message, Out, Records, Route, Stream, Told};
use crate::link::fingers::Head;
use crate::link::wire::Replica;

#[derive(Default)]
struct Edit {
    greeted: Option<Greeted>,
    vector: Changes<Author, u32>,
    takes: Changes<Author, ()>,
    proved: Changes<Author, u32>,
    ahead: Changes<Ahead, ()>,
    heads: Option<Heads<Changes<u64, u32>>>,
    lane: Option<bool>,
}

impl Edit {
    fn apply(self, peer: &mut Peer) {
        if let Some(greeted) = self.greeted {
            peer.greeted = greeted;
        }
        self.vector.apply(&mut peer.vector);
        self.takes.apply_set(&mut peer.takes);
        self.proved.apply(&mut peer.proved);
        self.ahead.apply_set(&mut peer.ahead);
        match self.heads {
            None => {}
            Some(Heads::Idle) => peer.heads = Heads::Idle,
            Some(Heads::Unacked(queued)) => {
                let mut held = match std::mem::take(&mut peer.heads) {
                    Heads::Unacked(held) => held,
                    Heads::Idle => BTreeMap::new(),
                };
                queued.apply(&mut held);
                peer.heads = Heads::Unacked(held);
            }
        }
        if let Some(lane) = self.lane {
            peer.lane = lane;
        }
    }
}

enum Touched {
    Open(Box<Edit>),
    Refused(Box<Edit>),
}

impl Touched {
    const fn edit(&self) -> &Edit {
        match self {
            Self::Open(edit) | Self::Refused(edit) => edit,
        }
    }

    const fn edit_mut(&mut self) -> &mut Edit {
        match self {
            Self::Open(edit) | Self::Refused(edit) => edit,
        }
    }
}

/// docs/spec/storage/end.md, Failed
#[must_use]
#[derive(Default)]
pub struct Delta {
    pub(super) out: Vec<Out>,
    links: BTreeMap<u32, Touched>,
    pub(super) unhand: Vec<u32>,
    pub(super) routes: Changes<u64, Route>,
    pub(super) told: Changes<(Author, u32), Rejection>,
    pub(super) carried: Vec<(Replica, Push)>,
    pub(super) asked: Vec<Told>,
    pub(super) brought: Vec<(u32, Records)>,
    pub(super) consumed: Option<(u32, usize)>,
}

impl Delta {
    /// docs/spec/sync/peers.yaml, Due
    #[must_use]
    pub fn moves(&self) -> bool {
        !(self.out.is_empty()
            && self.links.is_empty()
            && self.unhand.is_empty()
            && self.routes.is_empty()
            && self.told.is_empty()
            && self.carried.is_empty()
            && self.asked.is_empty()
            && self.brought.is_empty()
            && self.consumed.is_none())
    }
}

pub struct Draft<'a> {
    pub(super) stream: &'a Stream,
    pub(super) members: &'a Members,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) withheld: &'a BTreeSet<u32>,
    pub(super) delta: Delta,
    pub(super) kept: BTreeSet<(Author, u32)>,
    /// docs/spec/storage/ids.md, First
    pub(super) renamed: storage::Paired,
    /// docs/spec/sync/peers.yaml, Answered
    pub(super) covers: Option<&'a dyn storage::room::Covers>,
}

impl Deref for Draft<'_> {
    type Target = Stream;

    fn deref(&self) -> &Self::Target {
        self.stream
    }
}

impl<'a> Draft<'a> {
    pub(super) fn new(
        stream: &'a Stream,
        members: &'a Members,
        withheld: &'a BTreeSet<u32>,
    ) -> Self {
        Self {
            stream,
            members,
            withheld,
            delta: Delta::default(),
            kept: BTreeSet::new(),
            renamed: storage::Paired::default(),
            covers: None,
        }
    }

    pub fn finish(self) -> Delta {
        self.delta
    }

    pub(super) fn send(&mut self, link: u32, message: Message) {
        self.delta.out.push(Out::send(link, message));
    }

    fn edit(&self, link: u32) -> Option<&Edit> {
        self.delta.links.get(&link).map(Touched::edit)
    }

    fn edit_mut(&mut self, link: u32) -> &mut Edit {
        self.delta
            .links
            .entry(link)
            .or_insert_with(|| Touched::Open(Box::default()))
            .edit_mut()
    }

    pub(super) fn connected(&self, link: u32) -> bool {
        self.stream.links.contains_key(&link)
            && !matches!(self.delta.links.get(&link), Some(Touched::Refused(_)))
    }

    pub(super) fn end(&mut self, link: u32) {
        let mut edit = match self.delta.links.remove(&link) {
            Some(Touched::Open(edit) | Touched::Refused(edit)) => edit,
            None => Box::default(),
        };
        edit.heads = Some(Heads::Idle);
        self.delta.links.insert(link, Touched::Refused(edit));
    }

    pub(super) fn greeted(&self, link: u32) -> Option<Greeted> {
        self.edit(link)
            .and_then(|edit| edit.greeted)
            .or_else(|| self.stream.links.get(&link).map(|peer| peer.greeted))
    }

    pub(super) fn greeted_as(&mut self, link: u32, greeted: Greeted) {
        self.edit_mut(link).greeted = Some(greeted);
    }

    pub(super) fn vector(&self, link: u32, author: Author) -> Option<u32> {
        let held = &self.stream.links.get(&link)?.vector;
        match self.edit(link) {
            Some(edit) => edit.vector.get(held, &author),
            None => held.get(&author),
        }
        .copied()
    }

    /// docs/spec/sync/peers.yaml, Link
    pub(super) fn held_by(&mut self, link: u32, author: Author, turn: u32) {
        let held = self
            .vector(link, author)
            .unwrap_or_default()
            .max(turn.saturating_add(1));
        self.edit_mut(link).vector.insert(author, held);
    }

    pub(super) fn replace_vector(&mut self, link: u32, held: &BTreeMap<Author, u32>) {
        let edit = self.edit_mut(link);
        edit.ahead.clear();
        edit.vector.clear();
        for (author, turn) in held {
            edit.vector.insert(*author, *turn);
        }
    }

    pub(super) fn takes(&self, link: u32, author: Author) -> bool {
        self.stream.links.get(&link).is_some_and(|peer| {
            self.edit(link).map_or_else(
                || peer.takes.contains(&author),
                |edit| edit.takes.contains(&peer.takes, &author),
            )
        })
    }

    pub(super) fn take_from(&mut self, link: u32, author: Author) {
        self.edit_mut(link).takes.insert(author, ());
    }

    pub(super) fn proved(&self, link: u32, author: Author) -> Option<u32> {
        let held = &self.stream.links.get(&link)?.proved;
        match self.edit(link) {
            Some(edit) => edit.proved.get(held, &author),
            None => held.get(&author),
        }
        .copied()
    }

    pub(super) fn proof_sent(&mut self, link: u32, author: Author, cut: u32) {
        self.edit_mut(link).proved.insert(author, cut);
    }

    pub(super) fn hold_back(&mut self, link: u32, frame: Ahead) {
        self.edit_mut(link).ahead.insert(frame, ());
    }

    pub(super) fn reached(&mut self, link: u32, end: Ahead) -> Vec<Ahead> {
        let Some(peer) = self.stream.links.get(&link) else {
            return Vec::new();
        };
        let edit = self.edit_mut(link);
        let reached: Vec<Ahead> = edit.ahead.below(&peer.ahead, end).collect();
        for frame in &reached {
            edit.ahead.remove(*frame);
        }
        reached
    }

    /// docs/spec/sync/peers.yaml, Carried
    pub(super) fn laned(&mut self, link: u32, up: bool) {
        self.edit_mut(link).lane = Some(up);
        if !up {
            self.delta.unhand.push(link);
        }
    }

    fn queued(&self, link: u32) -> Option<&'a BTreeMap<u64, u32>> {
        match &self.stream.links.get(&link)?.heads {
            Heads::Unacked(queued) => Some(queued),
            Heads::Idle => None,
        }
    }

    fn queue(&mut self, link: u32) -> &mut Heads<Changes<u64, u32>> {
        let held = self.queued(link).is_some();
        self.edit_mut(link).heads.get_or_insert_with(|| {
            if held {
                Heads::Unacked(Changes::default())
            } else {
                Heads::Idle
            }
        })
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub(super) fn durable(&mut self, link: u32, head: Head) {
        const NONE: &BTreeMap<u64, u32> = &BTreeMap::new();
        let before = self.queued(link).unwrap_or(NONE);
        let heads = self.queue(link);
        match heads {
            Heads::Idle => {
                *heads = Heads::Unacked(Changes::cleared());
                self.send(link, Message::Heads { heads: vec![head] });
            }
            Heads::Unacked(queued) => {
                let turn = queued
                    .get(before, &head.author)
                    .map_or(head.turn, |turn| (*turn).max(head.turn));
                queued.insert(head.author, turn);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub(super) fn acked(&mut self, link: u32) {
        const NONE: &BTreeMap<u64, u32> = &BTreeMap::new();
        let before = self.queued(link).unwrap_or(NONE);
        let heads = self.queue(link);
        let Heads::Unacked(queued) = heads else {
            return;
        };
        let mut next: Vec<Head> = queued
            .iter(before)
            .map(|(author, turn)| Head {
                author: *author,
                turn: *turn,
            })
            .collect();
        if next.is_empty() {
            *heads = Heads::Idle;
            return;
        }
        queued.clear();
        next.sort_unstable_by_key(|head| head.author);
        self.send(link, Message::Heads { heads: next });
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub(super) fn heard_head(&mut self, link: u32, head: Head) {
        let mut route = self.route(head.author);
        if let Some(from) = route.heard(link, head.turn) {
            let author = Author::unpacked(head.author);
            self.send(link, Message::Take { author, from });
        }
        self.delta.routes.insert(head.author, route);
    }

    /// docs/spec/sync/peers.yaml, Fingers
    pub(super) fn placed_from(&mut self, author: Author, turn: u32, link: u32) {
        let mut route = self.route(author.packed());
        route.placed(turn, Some(link));
        self.delta.routes.insert(author.packed(), route);
    }

    fn route(&self, author: u64) -> Route {
        self.delta
            .routes
            .get(&self.stream.routes, &author)
            .copied()
            .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Room, Fingers
    pub(super) fn silence(&mut self, account: u32) {
        let stream = self.stream;
        for (link, peer) in &stream.links {
            if peer.author.account == account && self.connected(*link) {
                self.edit_mut(*link).heads = Some(Heads::Idle);
            }
        }
    }
}

impl Stream {
    pub fn publish(&mut self, delta: Delta) {
        for (link, touched) in delta.links {
            match touched {
                Touched::Open(edit) => {
                    if let Some(peer) = self.links.get_mut(&link) {
                        edit.apply(peer);
                    }
                }
                Touched::Refused(_) => self.unlinked(link),
            }
        }
        for link in delta.unhand {
            self.custody.unhand(link);
        }
        delta.routes.apply(&mut self.routes);
        delta.told.apply(&mut self.told);
        for (replica, push) in delta.carried {
            self.custody.brought(replica, push);
        }
        self.asked.extend(delta.asked);
        self.brought.extend(delta.brought);
        self.out.extend(delta.out);
        if let Some((link, at)) = delta.consumed
            && let Some(peer) = self.links.get_mut(&link)
        {
            peer.consume(at);
        }
    }
}
