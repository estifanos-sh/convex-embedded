//! docs/spec/storage/end.md, Failed; docs/spec/sync/peers.yaml, Forked

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use super::members::Members;
use super::{Author, Counts, Greeted, Head, Message, Out, Owed, Stream};

type Ahead = (u32, u32, Author, u32);

/// docs/spec/storage/end.md, Failed
#[must_use]
pub struct Delta {
    effects: Vec<Effect>,
    told: BTreeMap<(Author, u32), Option<Rejection>>,
    counts: Counts,
}

impl Delta {
    /// docs/spec/sync/peers.yaml, Due
    #[must_use]
    pub fn moves(&self) -> bool {
        !self.effects.is_empty() || !self.told.is_empty()
    }
}

pub(super) enum Effect {
    Out(Out),
    Consumed(u32, usize),
    Unlinked(u32),
    Greeted(u32, Greeted),
    Vector(u32, BTreeMap<Author, u32>),
    Held(u32, Author, u32),
    Proved(u32, Author, u32),
    Ahead(u32, Ahead),
    Released(u32, Ahead),
    Takes(u32, Author),
    Superseded(Author),
    Ended(u32),
    Silence(u32),
    Lane(u32, bool),
    Handed(super::wire::Replica, Box<super::Push>),
    Brought(u32, Vec<super::Records>),
    Asked(super::Told),
    Heard(u32, Head),
    Acked(u32),
    Durable(u32, Head),
    Placed(u64, u32, Option<u32>),
}

#[derive(Default)]
pub(super) struct Outputs(Vec<Effect>);

impl Outputs {
    pub(super) fn push(&mut self, out: Out) {
        self.0.push(Effect::Out(out));
    }

    pub(super) fn edit(&mut self, edit: Effect) {
        self.0.push(edit);
    }
}

/// docs/spec/sync/peers.yaml, Joined, Kept
#[derive(Clone, Default)]
pub(super) struct Rejection {
    pub(super) units: BTreeSet<u32>,
    holders: BTreeMap<Author, BTreeSet<u32>>,
}

impl Rejection {
    pub(super) const fn new(units: BTreeSet<u32>) -> Self {
        Self {
            units,
            holders: BTreeMap::new(),
        }
    }

    pub(super) fn hold(&mut self, device: Author, units: &[u32]) {
        let held = self.holders.entry(device).or_default();
        held.extend(units.iter().filter(|unit| self.units.contains(unit)));
    }

    pub(super) fn held(&self, device: Author) -> bool {
        self.holders.get(&device) == Some(&self.units)
    }
}

/// docs/spec/principles.yaml, Cost
pub(super) struct Told<'a> {
    held: &'a BTreeMap<(Author, u32), Rejection>,
    changed: BTreeMap<(Author, u32), Option<Rejection>>,
    cleared: bool,
}

impl Told<'_> {
    pub(super) fn contains_key(&self, key: &(Author, u32)) -> bool {
        self.get(key).is_some()
    }

    pub(super) fn get(&self, key: &(Author, u32)) -> Option<&Rejection> {
        match self.changed.get(key) {
            Some(value) => value.as_ref(),
            None if self.cleared => None,
            None => self.held.get(key),
        }
    }

    pub(super) fn get_mut(&mut self, key: &(Author, u32)) -> Option<&mut Rejection> {
        let held = self.get(key)?;
        if !self.changed.contains_key(key) {
            let held = held.clone();
            self.changed.insert(*key, Some(held));
        }
        self.changed.get_mut(key).and_then(Option::as_mut)
    }

    pub(super) fn insert(&mut self, key: (Author, u32), value: Rejection) {
        self.changed.insert(key, Some(value));
    }

    pub(super) fn remove(&mut self, key: &(Author, u32)) {
        self.changed.insert(*key, None);
    }

    pub(super) fn clear(&mut self) {
        self.cleared = true;
        self.changed.clear();
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&(Author, u32), &Rejection)> {
        self.held
            .iter()
            .filter(|(key, _)| !self.cleared && !self.changed.contains_key(key))
            .chain(
                self.changed
                    .iter()
                    .filter_map(|(key, value)| Some((key, value.as_ref()?))),
            )
    }
}

pub struct Draft<'a> {
    stream: &'a Stream,
    pub(super) members: &'a Members,
    pub(super) out: Outputs,
    pub(super) kept: BTreeSet<(Author, u32)>,
    pub(super) told: Told<'a>,
    pub(super) counts: Counts,
    /// docs/spec/storage/ids.md, First
    pub(super) renamed: storage::Paired,
    vectors: BTreeMap<(u32, Author), u32>,
    replaced: BTreeSet<u32>,
    takes: BTreeSet<(u32, Author)>,
    ahead: BTreeMap<(u32, Ahead), bool>,
    greetings: BTreeMap<u32, Greeted>,
    proved: BTreeMap<(u32, Author), u32>,
    removed: BTreeSet<u32>,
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
    pub(super) fn new(stream: &'a Stream, members: &'a Members) -> Self {
        Self {
            stream,
            members,
            out: Outputs::default(),
            kept: BTreeSet::new(),
            told: Told {
                held: &stream.told,
                changed: BTreeMap::new(),
                cleared: false,
            },
            counts: stream.counts,
            renamed: storage::Paired::default(),
            vectors: BTreeMap::new(),
            replaced: BTreeSet::new(),
            takes: BTreeSet::new(),
            ahead: BTreeMap::new(),
            greetings: BTreeMap::new(),
            proved: BTreeMap::new(),
            removed: BTreeSet::new(),
            covers: None,
        }
    }

    pub fn finish(mut self) -> Delta {
        if self.told.cleared {
            for key in self.told.held.keys() {
                self.told.changed.entry(*key).or_insert(None);
            }
        }
        Delta {
            effects: self.out.0,
            told: self.told.changed,
            counts: self.counts,
        }
    }

    pub(super) fn greeted(&self, link: u32) -> Option<Greeted> {
        self.greetings
            .get(&link)
            .copied()
            .or_else(|| self.links.get(&link).map(|far| far.greeted))
    }

    pub(super) fn greeting(&mut self, link: u32, greeted: Greeted) {
        self.greetings.insert(link, greeted);
        self.out.edit(Effect::Greeted(link, greeted));
    }

    pub(super) fn greeted_vector(&mut self, link: u32, held: BTreeMap<Author, u32>) {
        self.replaced.insert(link);
        self.vectors.retain(|(at, _), _| *at != link);
        self.ahead.retain(|(at, _), _| *at != link);
        for (author, turn) in &held {
            self.vectors.insert((link, *author), *turn);
        }
        self.out.edit(Effect::Vector(link, held));
    }

    pub(super) fn vector(&self, link: u32, author: Author) -> Option<u32> {
        self.vectors.get(&(link, author)).copied().or_else(|| {
            if self.replaced.contains(&link) {
                None
            } else {
                self.links.get(&link)?.vector.get(&author).copied()
            }
        })
    }

    pub(super) fn takes(&self, link: u32, author: Author) -> bool {
        self.takes.contains(&(link, author))
            || self
                .links
                .get(&link)
                .is_some_and(|far| far.takes.contains(&author))
    }

    pub(super) fn taking_from(&mut self, link: u32, author: Author) {
        self.takes.insert((link, author));
        self.out.edit(Effect::Takes(link, author));
    }

    pub(super) fn ahead(&mut self, link: u32, key: (u32, u32, Author, u32), held: bool) {
        self.ahead.insert((link, key), held);
        self.out.edit(if held {
            Effect::Ahead(link, key)
        } else {
            Effect::Released(link, key)
        });
    }

    pub(super) fn reached(
        &self,
        link: u32,
        end: (u32, u32, Author, u32),
    ) -> Vec<(u32, u32, Author, u32)> {
        self.links
            .get(&link)
            .into_iter()
            .flat_map(|far| far.ahead.range(..end))
            .filter(|key| {
                !self.replaced.contains(&link) && !self.ahead.contains_key(&(link, **key))
            })
            .copied()
            .chain(
                self.ahead
                    .range((link, (0, 0, Author::default(), 0))..(link, end))
                    .filter(|(_, held)| **held)
                    .map(|((_, key), _)| *key),
            )
            .collect()
    }

    pub(super) fn held_by(&mut self, link: u32, author: Author, turn: u32) {
        let held = self
            .vector(link, author)
            .unwrap_or_default()
            .max(turn.saturating_add(1));
        self.vectors.insert((link, author), held);
        self.out.edit(Effect::Held(link, author, held));
    }

    pub(super) fn proved(&self, link: u32, author: Author) -> Option<u32> {
        self.proved
            .get(&(link, author))
            .copied()
            .or_else(|| self.links.get(&link)?.proved.get(&author).copied())
    }

    pub(super) fn proof(&mut self, link: u32, author: Author, cut: u32) {
        self.proved.insert((link, author), cut);
        self.out.edit(Effect::Proved(link, author, cut));
    }

    pub(super) fn connected(&self, link: u32) -> bool {
        !self.removed.contains(&link) && self.links.contains_key(&link)
    }

    pub(super) fn unlinked(&mut self, link: u32) {
        self.removed.insert(link);
        self.out.edit(Effect::Unlinked(link));
    }
}

impl Stream {
    pub fn publish(&mut self, landing: Delta) {
        self.counts = landing.counts;
        for (key, value) in landing.told {
            match value {
                Some(value) => {
                    self.told.insert(key, value);
                }
                None => {
                    self.told.remove(&key);
                }
            }
        }
        for effect in landing.effects {
            self.publish_effect(effect);
        }
    }

    fn publish_effect(&mut self, effect: Effect) {
        match effect {
            Effect::Out(out) => self.out.push(out),
            Effect::Consumed(link, at) => {
                if let Some(far) = self.links.get_mut(&link) {
                    let (Owed::Fresh(input) | Owed::Again { input, .. }) = &mut far.inbound;
                    input.consume(at, &mut self.counts.copied);
                }
            }
            Effect::Unlinked(link) => self.unlinked(link),
            Effect::Greeted(link, greeted) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.greeted = greeted;
                }
            }
            Effect::Vector(link, vector) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.vector = vector;
                    far.ahead.clear();
                }
            }
            Effect::Held(link, author, held) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.vector.insert(author, held);
                }
            }
            Effect::Proved(link, author, cut) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.proved.insert(author, cut);
                }
            }
            Effect::Ahead(link, key) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.ahead.insert(key);
                }
            }
            Effect::Released(link, key) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.ahead.remove(&key);
                }
            }
            Effect::Takes(link, author) => {
                if let Some(far) = self.links.get_mut(&link) {
                    far.takes.insert(author);
                }
            }
            Effect::Superseded(author) => self.superseded(author),
            Effect::Ended(account) => self.ended(account),
            Effect::Silence(account) => self.silence(account),
            Effect::Lane(link, up) => self.laned(link, up),
            Effect::Handed(replica, push) => self.handed(replica, *push),
            Effect::Brought(link, records) => self.brought(link, records),
            Effect::Asked(told) => self.asked.push(told),
            Effect::Heard(link, head) => {
                if let Some(moved) = self.routes.heard(link, head) {
                    self.out.push(Out::Send {
                        link: moved.link,
                        message: Box::new(Message::Take {
                            author: super::Author::unpacked(moved.author),
                            from: moved.from,
                        }),
                    });
                }
            }
            Effect::Acked(link) => {
                if let Some(heads) = self.heads.acked(link) {
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Heads { heads }),
                    });
                }
            }
            Effect::Durable(link, head) => {
                if let Some(heads) = self.heads.durable(link, head) {
                    self.counts.heads += 1;
                    self.out.push(Out::Send {
                        link,
                        message: Box::new(Message::Heads { heads }),
                    });
                }
            }
            Effect::Placed(author, turn, link) => {
                if let Some(link) = link
                    && self
                        .routes
                        .route(author)
                        .is_none_or(|route| route.via.is_none())
                {
                    self.routes.chose(author, Some(link));
                }
                self.routes.placed(author, turn);
            }
        }
    }
}
