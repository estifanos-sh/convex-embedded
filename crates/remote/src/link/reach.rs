//! Which links this end holds and who each reaches: opening and ending a link, the tree of links, and the choice of an author's upstream.

use super::{
    BTreeMap, BTreeSet, Effect, EmbeddedStore, Entry, Event, Frame, Greeted, Inbound, Key, Link,
    Links, Message, Note, Queue, Signature, StorageError, Turn, Up, Waits,
};

impl Links {
    /// docs/spec/sync/peers.yaml, Members: a link to the member `peer` opened, its key proven, and
    /// the session took it (`endpoint::peer`, `Admit::Member`).
    pub fn opened(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        peer: Key,
    ) -> Result<(), StorageError> {
        self.ends.insert(
            link,
            Link {
                peer,
                greeted: Greeted::Awaited,
                takes: BTreeSet::new(),
                owed: Vec::new(),
                waiting: Waits::default(),
                far: BTreeMap::new(),
                sent: BTreeMap::new(),
                queue: Queue::default(),
                writable: true,
                inbound: Inbound::default(),
                carried: BTreeSet::new(),
                carrier: false,
            },
        );
        let hello = Message::Hello {
            vector: Self::vector(store)?,
            tips: self.tips.clone(),
        };
        self.counts.hellos += 1;
        let bytes = hello.encode();
        self.counts.hello_bytes += bytes.len() as u64;
        self.send(link, bytes);
        if self.takes() {
            self.send(link, Message::Lane(true).encode());
        }
        let held: Vec<Vec<u8>> = self
            .notes
            .values()
            .map(|note| Message::Note(note.clone()).encode())
            .collect();
        for bytes in held {
            self.counts.notes += 1;
            self.send(link, bytes);
        }
        self.note(store, peer, true)?;
        if !self.admitted.is_empty() {
            let admitted = self.admitted.iter().map(|(a, c)| (*a, *c)).collect();
            self.send(link, Message::Admitted(admitted).encode());
        }
        self.retree(store)
    }

    /// docs/spec/sync/peers.yaml, Members: the account log removed the device `key`. Its links
    /// close `identity`, no note naming it holds, so it leaves every tree, and no frame or record
    /// of its author is taken or sent on from then; a barrier that names one of its frames waits
    /// on nothing.
    pub fn removed(&mut self, store: &EmbeddedStore, key: Key) -> Result<(), StorageError> {
        if !self.removed.insert(key) {
            return Ok(());
        }
        self.restand = true;
        let links: Vec<u32> = self
            .ends
            .iter()
            .filter(|(_, open)| open.peer == key)
            .map(|(link, _)| *link)
            .collect();
        self.notes
            .retain(|(from, to), _| *from != key && *to != key);
        for near in self.forest.near(&key) {
            self.forest.remove(&key, &near);
        }
        self.counts.tree_visits = self.forest.visits();
        let gone: BTreeSet<u32> = self
            .signers
            .iter()
            .chain(&self.authors)
            .filter(|(_, of)| **of == key)
            .map(|(author, _)| *author)
            .collect();
        for open in self.ends.values_mut() {
            open.waiting
                .frames
                .retain(|waiting| !gone.contains(&waiting.frame.author));
            open.takes.retain(|author| !gone.contains(author));
        }
        self.stranded
            .frames
            .retain(|waiting| !gone.contains(&waiting.frame.author));
        self.arrived.retain(|(author, _), _| !gone.contains(author));
        self.verdicts
            .retain(|(author, _), _| !gone.contains(author));
        self.epoch += 1;
        self.records.retain(|(author, _), _| !gone.contains(author));
        self.pushing.retain(|(author, _)| !gone.contains(author));
        self.released.retain(|author, _| !gone.contains(author));
        for link in links {
            self.part(store, link, Event::Removed)?;
        }
        let mut leaves: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for author in &gone {
            if let Some(Up::Taken(link)) = self.upstreams.get(author).copied() {
                leaves.entry(link).or_default().push(*author);
                self.upstreams.insert(*author, Up::Left(link));
            }
        }
        for (link, authors) in leaves {
            self.send(link, Message::Leave(authors).encode());
        }
        self.retree(store)
    }

    /// docs/spec/sync/peers.yaml, Signed: whether `signature` is, over the frame's bytes, the
    /// key the directory gives the frame's author.
    pub(super) fn signed(&self, frame: &Frame, signature: &Signature) -> bool {
        let Some(key) = self.signers.get(&frame.author) else {
            return false;
        };
        let mut bytes = value::Writer::new();
        frame.encode(&mut bytes);
        seal::framed_by(key, &bytes.finish(), signature)
    }

    /// Whether the account log removed the device `author` names.
    pub(super) fn exiled(&self, author: u32) -> bool {
        [self.signers.get(&author), self.authors.get(&author)]
            .into_iter()
            .flatten()
            .any(|key| self.removed.contains(key))
    }

    /// A link ended, by either end or the transport.
    pub fn ended(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(gone) = self.ends.remove(&link) else {
            return Ok(());
        };
        self.restand = true;
        self.stranded.frames.extend(gone.waiting.frames);
        self.upstreams.retain(|_, up| up.link() != link);
        self.note(store, gone.peer, false)?;
        self.unhand(store, link)?;
        self.unkeep(Some(link));
        self.retree(store)?;
        self.custody(store)?;
        self.push();
        Ok(())
    }

    /// A link takes bytes again.
    pub fn writable(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        if let Some(open) = self.ends.get_mut(&link) {
            open.writable = true;
        }
        self.flush(store, link)
    }

    /// The lane to the deployment rose or fell: down, this end takes no record to push, and
    /// those handed it it has not pushed go back to their authors.
    pub fn lane(&mut self, store: &EmbeddedStore, up: bool) -> Result<(), StorageError> {
        let took = self.takes();
        self.lane = up;
        if !up {
            self.unkeep(None);
        }
        self.lanes(took);
        self.custody(store)?;
        self.push();
        Ok(())
    }

    /// This end's host pushes the records a member hands it (docs/spec/sync/peers.yaml,
    /// Carried): its links hear it takes them while its lane is up.
    pub fn carries(&mut self) {
        let took = self.takes();
        self.carrier = true;
        self.lanes(took);
    }

    /// Tells every link whether this end takes records to push, when that moved from `took`.
    pub(super) fn lanes(&mut self, took: bool) {
        let takes = self.takes();
        if takes == took {
            return;
        }
        let bytes = Message::Lane(takes).encode();
        for link in self.opened_links() {
            self.send(link, bytes.clone());
        }
    }

    /// Drops the records handed this end by custody, over `from` or every link, that it has not
    /// released to push: their author takes them back on the same event.
    pub(super) fn unkeep(&mut self, from: Option<u32>) {
        let kept = std::mem::take(&mut self.kept);
        for (key, link) in kept {
            if from.is_some_and(|from| from != link) {
                self.kept.insert(key, link);
            } else if !self.pushing.contains(&key) {
                self.records.remove(&key);
            }
        }
    }

    /// The machine refuses or closes `link` for `event` and lets go of it, as an end would
    /// (docs/spec/sync/peers.yaml, Link: its waiting frames keep waiting; Carried: the records
    /// handed over it come back), so it takes nothing more of the link.
    pub(super) fn part(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        event: Event,
    ) -> Result<(), StorageError> {
        self.counts.refused += 1;
        self.effects.push(Effect::Link { link, event });
        self.ended(store, link)
    }

    /// Whether the account log removed the device `key` (docs/spec/sync/peers.yaml, Members).
    #[must_use]
    pub fn exiles(&self, key: &Key) -> bool {
        self.removed.contains(key)
    }

    pub(super) fn opened_links(&self) -> Vec<u32> {
        self.ends.keys().copied().collect()
    }

    /// This end's own note of its link to `peer`, sent to every link.
    /// docs/spec/sync/peers.yaml, Tree: its generation is a stamp of the store's clock, so a note
    /// this end makes after a restart replaces every note it made before.
    pub(super) fn note(
        &mut self,
        store: &EmbeddedStore,
        peer: Key,
        open: bool,
    ) -> Result<(), StorageError> {
        let mut note = Note {
            from: self.key,
            author: self.me,
            to: peer,
            generation: store.session().note()?,
            open,
            signature: [0; 64],
        };
        note.signature = self.seed.said(&note.statement());
        self.heard(note.clone());
        let bytes = Message::Note(note).encode();
        for link in self.opened_links() {
            self.counts.notes += 1;
            self.send(link, bytes.clone());
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Tree
    pub(super) fn held_note(&self, note: &Note) -> bool {
        self.notes
            .get(&(note.from, note.to))
            .is_some_and(|held| held.generation >= note.generation)
    }

    /// Takes `note` where it is newer than the one held of its link and names no removed device;
    /// answers whether it was.
    pub(super) fn heard(&mut self, note: Note) -> bool {
        if self.authors.insert(note.author, note.from) != Some(note.from) {
            self.epoch += 1;
        }
        self.known.insert(note.author);
        if self.removed.contains(&note.from) || self.removed.contains(&note.to) {
            return false;
        }
        let key = (note.from, note.to);
        if self
            .notes
            .get(&key)
            .is_some_and(|held| held.generation >= note.generation)
        {
            return false;
        }
        let (from, to) = (note.from, note.to);
        let open = note.open && self.notes.get(&(to, from)).is_some_and(|back| back.open);
        self.notes.insert(key, note);
        self.counts.heard += 1;
        if open {
            self.forest.insert(&from, &to);
        } else {
            self.forest.remove(&from, &to);
        }
        self.counts.tree_visits = self.forest.visits();
        true
    }

    /// Whether the forest's part holding this end reaches `key`.
    pub(super) fn reaches(&self, key: &Key) -> bool {
        *key == self.key || self.hops.contains_key(key)
    }

    /// docs/spec/sync/peers.yaml, Tree: the link set is every link both its ends' notes say is
    /// open, its forest kept as each note moved it; a link of this end that joins the tree streams
    /// the far end's lack.
    pub(super) fn retree(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let moved = std::mem::replace(&mut self.walked, self.forest.version) != self.forest.version;
        let before = moved.then(|| {
            let hops = self.forest.hops(&self.key);
            self.counts.tree_visits = self.forest.visits();
            std::mem::replace(&mut self.hops, hops)
        });
        let was = std::mem::take(&mut self.tree);
        self.toward.clear();
        for (link, open) in &self.ends {
            if self.forest.spans(&self.key, &open.peer) {
                self.tree.insert(*link);
                self.toward.entry(open.peer).or_insert(*link);
            }
        }
        if self.tell(before.as_ref(), &was) {
            self.counts.reask_visits += store.fields().reask()? as u64;
        }
        self.push();
        self.rechoose();
        self.flush_all(store)
    }

    /// Tells each tree neighbour what this end holds of each author who left the link set: of
    /// those who left since `hops` was walked, every neighbour, and of all of them, each link that
    /// joined the tree since `tree`, so an end choosing where to take a left author's frames knows
    /// what each neighbour holds of it. Answers whether an author whose frames this end holds left
    /// since `hops` was walked: its verdicts now reach this end only from the deployment, so the
    /// rows of other members it filed since the last ask are asked of the log
    /// (docs/spec/fields/log.yaml, Spent).
    pub(super) fn tell(&mut self, hops: Option<&BTreeMap<Key, Key>>, tree: &BTreeSet<u32>) -> bool {
        let left = |key: Option<&Key>| key.is_none_or(|key| !self.reaches(key));
        let reached =
            |key: &Key| *key == self.key || hops.is_some_and(|hops| hops.contains_key(key));
        let mut all = Vec::new();
        let mut since = Vec::new();
        for (author, (counter, _)) in &self.held {
            let key = self.authors.get(author);
            if *author == self.me || *counter == Turn::default() || !left(key) {
                continue;
            }
            all.push((*author, *counter));
            if key.is_some_and(reached) {
                since.push((*author, *counter));
            }
        }
        for link in self.tree.clone() {
            let told = if tree.contains(&link) { &since } else { &all };
            if !told.is_empty() {
                self.send(link, Message::Holds(told.clone()).encode());
            }
        }
        !since.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Link: moves each author's upstream to the one `choose` names, a
    /// link still open first left and answered, a closed one at once; each `take` starts past
    /// what this end holds of the author and what the old link's `left` brought.
    pub(super) fn rechoose(&mut self) {
        let authors: Vec<u32> = self
            .known
            .iter()
            .copied()
            .filter(|author| *author != self.me && !self.exiled(*author))
            .collect();
        self.counts.tree_visits += authors.len() as u64;
        let mut takes: BTreeMap<u32, Vec<(u32, Turn)>> = BTreeMap::new();
        let mut leaves: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for author in authors {
            let want = self.choose(author);
            match self.upstreams.get(&author).copied() {
                Some(Up::Left(_)) => {}
                Some(Up::Taken(link)) if Some(link) == want => {}
                Some(Up::Taken(link)) if self.ends.contains_key(&link) => {
                    leaves.entry(link).or_default().push(author);
                    self.upstreams.insert(author, Up::Left(link));
                }
                _ => {
                    self.upstreams.remove(&author);
                    if let Some(link) = want {
                        let held = self
                            .held
                            .get(&author)
                            .map_or_default(|(counter, _)| *counter);
                        let floor = self.floors.get(&author).copied().unwrap_or_default();
                        takes
                            .entry(link)
                            .or_default()
                            .push((author, held.max(floor)));
                        self.upstreams.insert(author, Up::Taken(link));
                    }
                }
            }
        }
        for (link, authors) in leaves {
            self.send(link, Message::Leave(authors).encode());
        }
        for (link, take) in takes {
            self.send(link, Message::Take(take).encode());
        }
    }

    /// The link this end takes `author`'s frames over: the tree's way toward a reached author;
    /// for one who left, the tree link it takes them over now, unless a tree neighbour holds
    /// more of it than that link and this end, then the one that holds the most (the least key
    /// of those).
    pub(super) fn choose(&self, author: u32) -> Option<u32> {
        if let Some(key) = self.authors.get(&author)
            && self.reaches(key)
        {
            return self
                .hops
                .get(key)
                .and_then(|hop| self.toward.get(hop))
                .copied();
        }
        let mine = self
            .held
            .get(&author)
            .map_or_default(|(counter, _)| *counter);
        let far = |link: u32| {
            self.ends
                .get(&link)
                .and_then(|open| open.far.get(&author).copied())
                .unwrap_or_default()
        };
        let current = self
            .upstreams
            .get(&author)
            .map(|up| up.link())
            .filter(|link| self.tree.contains(link));
        let floor = current.map_or(mine, |link| far(link).max(mine));
        let best = self
            .tree
            .iter()
            .copied()
            .filter(|link| far(*link) > floor)
            .max_by_key(|link| {
                (
                    far(*link),
                    std::cmp::Reverse(self.ends.get(link).map(|open| open.peer)),
                )
            });
        best.or(current)
    }

    pub(super) fn vector(store: &EmbeddedStore) -> Result<Vec<Entry>, StorageError> {
        store
            .session()
            .vector()?
            .into_iter()
            .map(|(author, turn)| {
                Ok(Entry {
                    author,
                    turn,
                    chain: store.session().chain(author, turn)?,
                })
            })
            .collect()
    }
}
