//! What crosses the links: pushing records on, the barrier before each, and flushing what each link owes.

use super::{
    BTreeMap, Barrier, Decided, Effect, EmbeddedStore, Frame, Links, Message, Prior, Proof, Ranked,
    Record, Records, StorageError, Tip, Turn, Verdict, rank, told,
};

impl Links {
    /// docs/spec/sync/peers.yaml, Return: with the lane up, each record this member holds that
    /// the deployment lacks is pushed in stamp order, once its insert dependencies are admitted,
    /// or their authors left the link set with no record of them here, and an own record once no
    /// field row it stands on is unanswered here; an author is known by a
    /// note or by its frames the session holds, and every member the link set reaches is named
    /// by its own note, so a known author no note maps into the set has left; one neither names
    /// has not, so its dependants wait for the note; another author's record a need carried here
    /// is pushed only once that author left, which else pushes it itself. An author's records go as one run in
    /// counter order from the one after the last the deployment admitted, as one batch is
    /// admitted in order: a record that waits holds back every later one of its author, as one
    /// a neighbour pushes for this member does, and a custodian holding a later one than the
    /// run reaches waits for the one before it.
    pub(super) fn push(&mut self) {
        if !self.lane {
            return;
        }
        let mut released: Vec<Ranked> = Vec::new();
        let mut from = (0, Turn::default());
        while let Some((&(author, _), _)) = self.records.range(from..).next() {
            let floor = self.admitted.get(&author).copied().unwrap_or_default();
            let mut last = self
                .released
                .get(&author)
                .copied()
                .unwrap_or_default()
                .max(floor);
            while let Some((&key, record)) = self
                .records
                .range((
                    std::ops::Bound::Excluded((author, last)),
                    std::ops::Bound::Included((author, Turn::MAX)),
                ))
                .next()
                .filter(|(key, _)| key.1.follows(last))
            {
                self.counts.push_visits += 1;
                if !self.pushing.contains(&key) {
                    if self.waits(key, record) {
                        break;
                    }
                    released.push((rank(&record.frame), key));
                }
                last = key.1;
            }
            self.released.insert(author, last);
            from = (author.saturating_add(1), Turn::default());
            if author == u32::MAX {
                break;
            }
        }
        released.sort_unstable();
        for (_, key) in released {
            self.pushing.insert(key);
            self.counts.pushed += 1;
            self.effects.push(Effect::Push {
                author: key.0,
                counter: key.1,
            });
        }
    }

    /// Whether the record `key` waits: handed to a neighbour, carried here while its author
    /// pushes it, standing on a record not admitted whose author is in the link set or whose
    /// record this end holds, or an own record standing on a row held unanswered.
    pub(super) fn waits(&self, key: (u32, Turn), record: &Record) -> bool {
        if key.0 == self.me && self.handed.contains_key(&key.1) {
            return true;
        }
        let carried = key.0 != self.me && !self.kept.contains_key(&key) && !self.left(key.0);
        carried
            || record.frame.needs.iter().any(|need| {
                let at = Turn::new(need.draw, need.counter);
                let admitted = self
                    .admitted
                    .get(&need.author)
                    .is_some_and(|through| *through >= at);
                !admitted
                    && (!self.left(need.author) || self.records.contains_key(&(need.author, at)))
            })
            || (key.0 == self.me && self.standing.contains(&key.1))
    }

    /// Whether `author` left the link set: known by a note or by its frames the session holds,
    /// and no note maps it into the set.
    pub(super) fn left(&self, author: u32) -> bool {
        (self.framed.contains(&author) || self.authors.contains_key(&author))
            && self
                .authors
                .get(&author)
                .is_none_or(|key| !self.reaches(key))
    }

    pub(super) fn admit(&mut self, author: u32, counter: Turn) -> bool {
        let through = self.admitted.entry(author).or_default();
        if *through >= counter {
            return false;
        }
        *through = counter;
        let gone = (author, Turn::default())..=(author, counter);
        while let Some(key) = self.records.range(gone.clone()).next().map(|(key, _)| *key) {
            self.counts.admit_visits += 1;
            self.records.remove(&key);
        }
        while let Some(key) = self.pushing.range(gone.clone()).next().copied() {
            self.counts.admit_visits += 1;
            self.pushing.remove(&key);
        }
        while let Some(key) = self.kept.range(gone.clone()).next().map(|(key, _)| *key) {
            self.counts.admit_visits += 1;
            self.kept.remove(&key);
        }
        if author == self.me {
            let after = counter.after();
            self.handed = self.handed.split_off(&after);
            let standing = self.standing.split_off(&after);
            for gone in std::mem::replace(&mut self.standing, standing) {
                self.unwait(gone);
            }
            self.solo = self.solo.split_off(&after);
        }
        true
    }

    /// Whether a `rejected` its link brought is its author's: signed by the author's directory
    /// key, or carrying another frame the author signed at its turn; any other verdict needs no
    /// proof (docs/spec/sync/peers.yaml, Released, Signed).
    pub(super) fn vouched(&self, verdict: &Verdict) -> bool {
        if !verdict.rejected {
            return true;
        }
        match &verdict.proof {
            None => false,
            Some(Proof::Signed(vouch)) => self.signers.get(&verdict.author).is_some_and(|key| {
                seal::said_by(
                    key,
                    &Verdict::statement(verdict.author, verdict.counter),
                    vouch,
                )
            }),
            Some(Proof::Forked(forked)) => {
                (forked.0.author, forked.0.turn()) == (verdict.author, verdict.counter)
                    && self.signed(&forked.0, &forked.1)
            }
        }
    }

    pub(super) fn verdict(
        &mut self,
        store: &EmbeddedStore,
        verdict: Verdict,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        let key = (verdict.author, verdict.counter);
        // docs/spec/sync/peers.yaml, Released: this member's own record is decided by its own
        // deployment's answer alone, so a link's word on it is not taken, kept or sent on.
        if from.is_some() && verdict.author == self.me {
            return Ok(());
        }
        let Some(frame) = store.session().frame(verdict.author, verdict.counter)? else {
            match from {
                Some(from) if self.arrived.contains_key(&key) => {
                    let kept = self
                        .verdicts
                        .get(&key)
                        .is_some_and(|(held, _)| held.rejected);
                    if !kept {
                        self.counts.pending += 1;
                        self.verdicts.insert(key, (verdict, from));
                    }
                }
                _ => self.counts.unheld += 1,
            }
            return Ok(());
        };
        match (store.session().verdict(&frame)?, &verdict.proof) {
            (Some(Decided::Rejected(None)), Some(Proof::Signed(vouch))) if verdict.rejected => {
                store.session().vouch(key.0, key.1, vouch)?;
            }
            (Some(_), _) if from.is_some() => return Ok(()),
            (_, Some(Proof::Forked(forked))) if forked.0 == frame => {
                self.counts.unheld += 1;
                return Ok(());
            }
            _ => {
                if from.is_some() && matches!(verdict.proof, Some(Proof::Forked(_))) {
                    self.counts.equivocated += 1;
                }
                self.decide(store, &verdict)?;
            }
        }
        if (!verdict.rejected && verdict.inserts.is_empty())
            || (verdict.rejected && verdict.proof.is_none())
        {
            return Ok(());
        }
        let bytes = Message::Verdict(verdict).encode();
        for link in self.tree.clone() {
            if Some(link) != from {
                self.counts.verdicts += 1;
                self.send(link, bytes.clone());
            }
        }
        self.flush_all(store)
    }

    /// Queues `frame` for every link but `from` whose far end takes its author from this end and
    /// lacks it, with its barrier.
    pub(super) fn forward(
        &mut self,
        store: &EmbeddedStore,
        frame: &Frame,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.exiled(frame.author) {
            return Ok(());
        }
        for link in self.opened_links() {
            if Some(link) == from {
                continue;
            }
            let Some(open) = self.ends.get(&link) else {
                continue;
            };
            let far = open.far.get(&frame.author).copied().unwrap_or_default();
            if !open.takes.contains(&frame.author) || far >= frame.turn() {
                continue;
            }
            let past = self.barrier(store, link, frame)?;
            let Some(open) = self.ends.get_mut(&link) else {
                continue;
            };
            open.far.insert(frame.author, frame.turn());
            self.counts.coalesced += open.queue.push(self.me, frame.clone(), past);
            self.flush(store, link)?;
        }
        Ok(())
    }

    /// `frame`'s barrier on `link`: of each other author, the last frame this end holds whose
    /// stamp is below the frame's and the far end is not known to hold, nor will before it; the
    /// author's frames are in stamp order, so the walk down from its last ends at the first below.
    pub(super) fn barrier(
        &self,
        store: &EmbeddedStore,
        link: u32,
        frame: &Frame,
    ) -> Result<Barrier, StorageError> {
        let Some(open) = self.ends.get(&link) else {
            return Ok(Vec::new());
        };
        let mut past = Vec::new();
        for (author, (last, stamp)) in &self.held {
            let far = open.far.get(author).copied().unwrap_or_default();
            if *author == frame.author || *last <= far {
                continue;
            }
            if *stamp < frame.stamp {
                past.push((*author, *last));
                continue;
            }
            let mut at = *last;
            while let Some(earlier) = store.session().before(*author, at)? {
                if earlier.turn() <= far {
                    break;
                }
                if earlier.stamp < frame.stamp {
                    past.push((*author, earlier.turn()));
                    break;
                }
                at = earlier.turn();
            }
        }
        Ok(past)
    }

    /// docs/spec/sync/peers.yaml, Link: the far end takes each author's frames from this end past
    /// a counter: what this end holds past it streams in stamp order, each frame with its
    /// barrier, the walk over each other author's frames the far end lacks advancing with the
    /// stamps, then each frame as this end places it.
    pub(super) fn take(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        take: &[(u32, Turn)],
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        for (author, after) in take {
            self.known.insert(*author);
            open.takes.insert(*author);
            let far = open.far.entry(*author).or_default();
            *far = (*far).max(*after);
            let sent = open.sent.entry(*author).or_default();
            *sent = (*sent).max(*after);
        }
        let far = open.far.clone();
        let takes = open.takes.clone();
        let mut lacked = Vec::new();
        let mut others: BTreeMap<u32, Vec<(u64, Turn)>> = BTreeMap::new();
        for (author, (last, _)) in &self.held {
            let held = far.get(author).copied().unwrap_or_default();
            if *last <= held || self.exiled(*author) {
                continue;
            }
            let asked = take.iter().any(|(of, _)| of == author);
            for (mut frame, chain) in store.session().frames(*author, held)? {
                if *author == self.me && chain.is_none() {
                    store.replica().arm()?;
                    let seed = &self.seed;
                    match store
                        .session()
                        .send(frame.turn(), &mut |bytes| seed.framed(bytes))?
                    {
                        Some(sent) => frame = sent,
                        None => continue,
                    }
                }
                if asked {
                    lacked.push(frame);
                } else if !takes.contains(author) {
                    others
                        .entry(*author)
                        .or_default()
                        .push((frame.stamp, frame.turn()));
                }
            }
        }
        lacked.sort_unstable_by_key(rank);
        let mut at: BTreeMap<u32, usize> = BTreeMap::new();
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        for frame in lacked {
            let mut past = Vec::new();
            for (author, frames) in &others {
                let next = at.entry(*author).or_default();
                while frames
                    .get(*next)
                    .is_some_and(|(stamp, _)| *stamp < frame.stamp)
                {
                    *next += 1;
                }
                if let Some((_, counter)) = next.checked_sub(1).and_then(|last| frames.get(last)) {
                    past.push((*author, *counter));
                }
            }
            let far = open.far.entry(frame.author).or_default();
            *far = (*far).max(frame.turn());
            self.counts.coalesced += open.queue.push(self.me, frame, past);
        }
        self.flush(store, link)
    }

    pub(super) const fn takes(&self) -> bool {
        self.lane && self.carrier
    }

    /// Writes what `link`'s queue holds, while it takes bytes: each frame with the chain before
    /// it where the stream did not carry the frame before it, then each `left` owed.
    pub(super) fn flush(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        if !open.writable || (open.queue.frames.is_empty() && open.owed.is_empty()) {
            return Ok(());
        }
        let frames = open.queue.take();
        let mut out = Vec::new();
        for (frame, past) in frames {
            let continues = open
                .sent
                .get(&frame.author)
                .is_some_and(|sent| frame.turn().follows(*sent));
            let prior = if continues {
                None
            } else if let Some(before) = frame.turn().before() {
                match store.session().chain(frame.author, before)? {
                    Some(chain) => Some(Prior::After(chain)),
                    None if frame.author == self.me => Some(Prior::First),
                    None => None,
                }
            } else {
                Some(Prior::First)
            };
            let Some(signature) = store.session().signature(frame.author, frame.turn())? else {
                continue;
            };
            open.sent.insert(frame.author, frame.turn());
            let (author, counter) = (frame.author, frame.turn());
            let decided = store
                .session()
                .verdict(&frame)?
                .and_then(|decided| told(author, counter, decided));
            let bytes = Message::Frame {
                prior,
                signature,
                frame,
                past,
            }
            .encode();
            self.counts.frames += 1;
            self.counts.frame_bytes += bytes.len() as u64;
            out.extend_from_slice(&bytes);
            if let Some(verdict) = decided {
                self.counts.verdicts += 1;
                out.extend_from_slice(&Message::Verdict(verdict).encode());
            }
        }
        if !open.owed.is_empty() {
            let left = std::mem::take(&mut open.owed)
                .into_iter()
                .map(|author| (author, open.sent.get(&author).copied().unwrap_or_default()))
                .collect();
            out.extend_from_slice(&Message::Left(left).encode());
        }
        open.writable = false;
        self.send(link, out);
        Ok(())
    }

    pub(super) fn flush_all(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        for link in self.opened_links() {
            self.flush(store, link)?;
        }
        Ok(())
    }

    pub(super) fn send(&mut self, link: u32, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.counts.bytes += bytes.len() as u64;
        self.counts.messages += 1;
        self.effects.push(Effect::Send { link, bytes });
    }

    /// docs/spec/sync/peers.yaml, Keyrings: the keyrings this end holds moved, told to every link.
    pub fn keyrings(&mut self, tips: Vec<Tip>) {
        if tips == self.tips {
            return;
        }
        self.tips = tips;
        for link in self.opened_links() {
            self.tips(link, false);
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: this end's tips to `link`, `reply` when they answer
    /// the far end's, which answers them with records alone.
    pub fn tips(&mut self, link: u32, reply: bool) {
        if (self.tips.is_empty() && !reply) || !self.ends.contains_key(&link) {
            return;
        }
        self.counts.tips += 1;
        let bytes = Message::Tips {
            tips: self.tips.clone(),
            reply,
        }
        .encode();
        self.send(link, bytes);
    }

    /// docs/spec/sync/peers.yaml, Keyrings: key records the far end of `link` lacks.
    pub fn keys(&mut self, link: u32, records: Vec<Records>) {
        if records.is_empty() || !self.ends.contains_key(&link) {
            return;
        }
        let bytes = Message::Keys(records).encode();
        self.counts.keys += 1;
        self.counts.key_bytes += bytes.len() as u64;
        self.send(link, bytes);
    }
}
