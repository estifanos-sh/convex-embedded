//! What a link says: the messages received, the holds they set, and the custody of a record until it is decided.

use super::{
    Arrival, BTreeMap, Effect, EmbeddedStore, Entry, Event, Fault, Frame, Given, Greeted, Hello,
    Image, Link, Links, Message, Proof, Push, Record, Replica, Signature, StorageError, Turn, Up,
    Verdict, Waits, told,
};

impl Links {
    /// Bytes of a link's stream arrived.
    pub fn received(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        let (messages, mut fault) = open.read(bytes, &mut self.counts.copied);
        let mut arrived = false;
        for message in messages {
            // docs/spec/sync/peers.yaml, Bounded
            let Some(message) = message.listed(&self.signers) else {
                self.counts.strangers += 1;
                continue;
            };
            let Some(open) = self.ends.get_mut(&link) else {
                break;
            };
            match (open.greeted, matches!(message, Message::Hello { .. })) {
                (Greeted::Awaited, true) => open.greeted = Greeted::Held,
                (Greeted::Held, false) => {}
                (Greeted::Awaited, false) | (Greeted::Held, true) => {
                    fault = Some(Fault::Garbled);
                    break;
                }
            }
            match message {
                Message::Frame { frame, .. } if self.exiled(frame.author) => {
                    self.counts.exiled += 1;
                }
                Message::Frame {
                    signature, frame, ..
                } if !self.signed(&frame, &signature) => {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Note(ref note) if self.held_note(note) => {
                    self.counts.notes_held += 1;
                }
                Message::Note(ref note)
                    if !seal::said_by(&note.from, &note.statement(), &note.signature) =>
                {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Verdict(ref verdict) if !self.vouched(verdict) => {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Frame {
                    prior,
                    signature,
                    frame,
                    past,
                } => {
                    let given = prior.map(|prior| Given {
                        author: frame.author,
                        turn: frame.turn(),
                        prior,
                    });
                    if self
                        .upstreams
                        .get(&frame.author)
                        .is_none_or(|up| up.link() != link)
                    {
                        self.counts.off_tree += 1;
                    }
                    if let Some(open) = self.ends.get_mut(&link) {
                        *self
                            .arrived
                            .entry((frame.author, frame.turn()))
                            .or_default() += 1;
                        open.waiting.frames.push(Arrival {
                            frame,
                            given,
                            signature,
                            past,
                        });
                        arrived = true;
                    }
                }
                other => {
                    if std::mem::take(&mut arrived) {
                        self.release(store)?;
                    }
                    self.message(store, link, other)?;
                    if !self.ends.contains_key(&link) {
                        break;
                    }
                }
            }
        }
        if arrived {
            self.release(store)?;
        }
        if let Some(fault) = fault
            && self.ends.contains_key(&link)
        {
            self.part(store, link, Event::Fault(fault))?;
        }
        self.flush_all(store)
    }

    pub(super) fn message(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        message: Message,
    ) -> Result<(), StorageError> {
        match message {
            Message::Hello { vector, tips } => {
                if !tips.is_empty() {
                    self.effects.push(Effect::Tips {
                        link,
                        tips,
                        reply: false,
                    });
                }
                self.hello(store, link, &vector)
            }
            Message::Take(take) => self.take(store, link, &take),
            Message::Leave(authors) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    for author in authors {
                        open.takes.remove(&author);
                        open.owed.push(author);
                    }
                }
                self.flush(store, link)
            }
            Message::Left(left) => {
                for (author, through) in left {
                    if self.upstreams.get(&author) == Some(&Up::Left(link)) {
                        self.upstreams.remove(&author);
                        let floor = self.floors.entry(author).or_default();
                        *floor = (*floor).max(through);
                    }
                }
                self.rechoose();
                Ok(())
            }
            Message::Holds(holds) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    for (author, counter) in holds {
                        self.known.insert(author);
                        let far = open.far.entry(author).or_default();
                        *far = (*far).max(counter);
                    }
                }
                self.rechoose();
                Ok(())
            }
            Message::Frame { .. } => Ok(()),
            Message::Verdict(verdict) => self.verdict(store, verdict, Some(link)),
            Message::Undecided(records) => self.undecided(store, link, records),
            Message::Note(note) => {
                if self.heard(note.clone()) {
                    let bytes = Message::Note(note).encode();
                    for other in self.opened_links() {
                        if other != link {
                            self.counts.notes += 1;
                            self.send(other, bytes.clone());
                        }
                    }
                    self.retree(store)?;
                }
                Ok(())
            }
            Message::Carried {
                to,
                replica,
                frame,
                push,
            } => {
                self.carried(link, to, replica, frame, *push);
                Ok(())
            }
            Message::Lane(takes) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    open.carrier = takes;
                }
                if !takes {
                    self.unhand(store, link)?;
                }
                self.custody(store)?;
                self.push();
                Ok(())
            }
            Message::Tips { tips, reply } => {
                self.effects.push(Effect::Tips { link, tips, reply });
                Ok(())
            }
            Message::Keys(records) => {
                self.effects.push(Effect::Keys { link, records });
                Ok(())
            }
            Message::Admitted(admitted) => {
                for (author, counter) in admitted {
                    if self.admit(author, counter) {
                        self.announce(author, counter, Some(link));
                    }
                }
                self.push();
                Ok(())
            }
        }
    }

    pub(super) fn hello(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        vector: &[Entry],
    ) -> Result<(), StorageError> {
        if !self.holds(store, link, vector)? {
            return Ok(());
        }
        let Some(open) = self.ends.get(&link) else {
            return Ok(());
        };
        self.effects.push(Effect::Link {
            link,
            event: Event::Hello(Hello::Held),
        });
        let mut undecided = store.session().undecided()?;
        undecided
            .retain(|(author, counter)| open.far.get(author).is_some_and(|far| counter <= far));
        let replay: Vec<Vec<u8>> = undecided
            .chunks(value::Limits::ARRAY_ITEMS)
            .map(|page| Message::Undecided(page.to_vec()).encode())
            .collect();
        for bytes in replay {
            self.counts.replayed += bytes.len() as u64;
            self.send(link, bytes);
        }
        self.counts.reask_visits += store.fields().reask()? as u64;
        self.custody(store)?;
        self.push();
        self.rechoose();
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Chain: compares the far end's chains with this end's, refusing
    /// the link `identity` on a difference, and takes its vector as what it holds; answers
    /// whether the link stands.
    pub(super) fn holds(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        vector: &[Entry],
    ) -> Result<bool, StorageError> {
        for entry in vector {
            let Some(theirs) = entry.chain else {
                continue;
            };
            if let Some(mine) = store.session().chain(entry.author, entry.turn)?
                && mine != theirs
            {
                self.part(store, link, Event::Hello(Hello::Forked))?;
                return Ok(false);
            }
        }
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(false);
        };
        for entry in vector {
            self.known.insert(entry.author);
            let far = open.far.entry(entry.author).or_default();
            *far = (*far).max(entry.turn);
            let sent = open.sent.entry(entry.author).or_default();
            *sent = (*sent).max(entry.turn);
        }
        Ok(true)
    }

    /// Places every waiting frame that may be placed, each link's in one commit and those a
    /// closed link stranded in another, until none may.
    pub(super) fn release(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        loop {
            let mut moved = false;
            for link in self.opened_links() {
                let Some(open) = self.ends.get_mut(&link) else {
                    continue;
                };
                let mut waits = std::mem::take(&mut open.waiting);
                let ready = self.ready(&mut waits);
                if let Some(open) = self.ends.get_mut(&link) {
                    open.waiting = waits;
                }
                if !ready.is_empty() {
                    moved = true;
                    self.place(store, Some(link), ready)?;
                }
            }
            let mut waits = std::mem::take(&mut self.stranded);
            let ready = self.ready(&mut waits);
            self.stranded = waits;
            if !ready.is_empty() {
                moved = true;
                self.place(store, None, ready)?;
            }
            if !moved {
                return Ok(());
            }
        }
    }

    /// Takes from frames that arrived in order those that may be placed, the rest kept waiting: a
    /// frame waits until this end holds its barrier and every frame before it with a lesser
    /// stamp, so each wait is on a frame of a lesser stamp and none is circular.
    pub(super) fn ready(&mut self, waits: &mut Waits) -> Vec<Arrival> {
        if waits.epoch != self.epoch {
            *waits = Waits {
                frames: std::mem::take(&mut waits.frames),
                scanned: 0,
                lowest: u64::MAX,
                epoch: self.epoch,
            };
        }
        let mut ready = Vec::new();
        if waits.scanned == waits.frames.len() {
            return ready;
        }
        let arrived = waits.frames.split_off(waits.scanned);
        for waiting in arrived {
            self.counts.release_visits += 1;
            let stamp = waiting.frame.stamp;
            let holds = waiting.past.iter().all(|(author, counter)| {
                self.held
                    .get(author)
                    .is_some_and(|(through, _)| through >= counter)
                    || self.exiled(*author)
            });
            if holds && stamp < waits.lowest {
                ready.push(waiting);
            } else {
                waits.lowest = waits.lowest.min(stamp);
                waits.frames.push(waiting);
            }
        }
        waits.scanned = waits.frames.len();
        ready
    }

    /// Places the frames `ready` in one commit, refusing the link on a fork, and sends each on
    /// to the links whose far ends take its author from this end.
    pub(super) fn place(
        &mut self,
        store: &EmbeddedStore,
        link: Option<u32>,
        ready: Vec<Arrival>,
    ) -> Result<(), StorageError> {
        let given: Vec<Given> = ready.iter().filter_map(|waiting| waiting.given).collect();
        let signatures: Vec<Signature> = ready.iter().map(|waiting| waiting.signature).collect();
        let taken: Vec<Frame> = ready.into_iter().map(|waiting| waiting.frame).collect();
        let placed = store.session().place(&taken, &given, &signatures)?;
        self.epoch += 1;
        self.counts.duplicates += placed.skipped as u64;
        for frame in &taken {
            let key = (frame.author, frame.turn());
            if let Some(copies) = self.arrived.get_mut(&key) {
                *copies = copies.saturating_sub(1);
                if *copies == 0 {
                    self.arrived.remove(&key);
                }
            }
        }
        for (author, counter) in &placed.forked {
            let held = store.session().frame(*author, *counter)?;
            let forked = taken
                .iter()
                .zip(&signatures)
                .find(|(frame, _)| {
                    (frame.author, frame.turn()) == (*author, *counter)
                        && held.as_ref() != Some(*frame)
                })
                .map(|(frame, signature)| (frame.clone(), *signature));
            if let Some(forked) = forked {
                self.equivocated(store, (*author, *counter), forked)?;
            }
        }
        let mut rows = Vec::new();
        let mut known = false;
        let mut rose = BTreeMap::new();
        for frame in &taken {
            if frame.draw > 0 && frame.turn().before().is_none() && frame.succeeds.is_some() {
                self.counts.successions += 1;
            }
            if let Some(link) = link {
                if let Some(open) = self.ends.get_mut(&link) {
                    let far = open.far.entry(frame.author).or_default();
                    *far = (*far).max(frame.turn());
                    let sent = open.sent.entry(frame.author).or_default();
                    *sent = (*sent).max(frame.turn());
                }
                self.via.insert(frame.author, link);
            }
            known |= self.framed.insert(frame.author);
            self.known.insert(frame.author);
            let held = self.held.entry(frame.author).or_default();
            if frame.turn() > held.0 {
                *held = (frame.turn(), frame.stamp);
                if self
                    .authors
                    .get(&frame.author)
                    .is_none_or(|key| !self.reaches(key))
                {
                    rose.insert(frame.author, frame.turn());
                }
            }
            for image in &frame.images {
                let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
                rows.push((table.clone(), row_id.clone()));
            }
            self.forward(store, frame, link)?;
            if let Some(toward) = link.or_else(|| self.via.get(&frame.author).copied()) {
                self.need(toward, frame);
            }
        }
        if placed.commit.is_none() {
            rows.clear();
        }
        if !placed.held.is_empty() {
            self.effects.push(Effect::Filed { held: placed.held });
        }
        rows.extend(placed.rendered);
        if !rows.is_empty() {
            rows.sort_unstable();
            rows.dedup();
            self.effects.push(Effect::Held { rows });
        }
        let heard: Vec<(Verdict, u32)> = taken
            .iter()
            .filter_map(|frame| self.verdicts.remove(&(frame.author, frame.turn())))
            .collect();
        for (verdict, from) in heard {
            self.verdict(store, verdict, Some(from))?;
        }
        if !rose.is_empty() {
            self.counts.reask_visits += store.fields().reask()? as u64;
            let bytes = Message::Holds(rose.into_iter().collect()).encode();
            for other in self.tree.clone() {
                if Some(other) != link {
                    self.send(other, bytes.clone());
                }
            }
        }
        if known {
            self.push();
        }
        Ok(())
    }

    /// Takes a verdict on a frame this member holds: a rejected record's cells go back, interim,
    /// its author's signature kept beside the frame; the hosted ids it names of the rows it
    /// inserted are asked of the deployment, whose answer alone files them
    /// (docs/spec/sync/pages.yaml, Echo).
    pub(super) fn decide(
        &mut self,
        store: &EmbeddedStore,
        verdict: &Verdict,
    ) -> Result<(), StorageError> {
        let (commit, rows) = if verdict.rejected {
            let rows = store
                .session()
                .frame(verdict.author, verdict.counter)?
                .map_or_else(Vec::new, |frame| {
                    frame
                        .images
                        .iter()
                        .map(|image| {
                            let (Image::Value { table, row_id, .. }
                            | Image::Deleted { table, row_id }) = image;
                            (table.clone(), row_id.clone())
                        })
                        .collect::<Vec<_>>()
                });
            let vouch = match &verdict.proof {
                Some(Proof::Signed(vouch)) => Some(vouch),
                Some(Proof::Forked(_)) | None => None,
            };
            let (commit, held) = store
                .session()
                .retract(verdict.author, verdict.counter, vouch)?;
            if !held.is_empty() {
                self.effects.push(Effect::Filed { held });
            }
            (commit, rows)
        } else {
            let named: Vec<(String, String)> = verdict
                .inserts
                .iter()
                .map(|(table, minted, _)| (table.clone(), minted.clone()))
                .collect();
            let inserts = store.session().unfiled(&named)?;
            if !inserts.is_empty() {
                self.effects.push(Effect::Resolve { inserts });
            }
            return Ok(());
        };
        if commit.is_some() {
            let mut rows = rows;
            rows.sort_unstable();
            rows.dedup();
            self.effects.push(Effect::Held { rows });
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Carried (need): `frame` names an insert this member holds the
    /// record of, unadmitted: the record goes back toward the frame's author.
    pub(super) fn need(&mut self, link: u32, frame: &Frame) {
        for need in &frame.needs {
            if self
                .admitted
                .get(&need.author)
                .is_some_and(|through| *through >= Turn::new(need.draw, need.counter))
            {
                continue;
            }
            self.carry(
                link,
                (need.author, Turn::new(need.draw, need.counter)),
                Some(frame.author),
            );
        }
    }

    /// Sends the record `key` over `link`, once.
    pub(super) fn carry(&mut self, link: u32, key: (u32, Turn), to: Option<u32>) {
        if key.0 == self.me && self.solo.contains(&key.1) {
            return;
        }
        let Some(record) = self.records.get(&key) else {
            return;
        };
        let Some(open) = self.ends.get_mut(&link) else {
            return;
        };
        if self.authors.get(&key.0) == Some(&open.peer) || !open.carried.insert(key) {
            return;
        }
        let bytes = Message::Carried {
            to,
            replica: record.replica,
            frame: record.frame.clone(),
            push: Box::new(record.push.clone()),
        }
        .encode();
        self.counts.carried += 1;
        self.counts.carried_bytes += bytes.len() as u64;
        self.send(link, bytes);
    }

    /// A record to push reached this end: it is held, never placed, since its frame reaches
    /// the end by the stream in its causal place (docs/spec/sync/peers.yaml, Carried).
    pub(super) fn carried(
        &mut self,
        link: u32,
        to: Option<u32>,
        replica: Replica,
        frame: Frame,
        push: Push,
    ) {
        let key = (frame.author, frame.turn());
        if let Some(open) = self.ends.get_mut(&link) {
            open.carried.insert(key);
        }
        if self.exiled(key.0)
            || self
                .admitted
                .get(&key.0)
                .is_some_and(|through| *through >= key.1)
        {
            return;
        }
        self.records.entry(key).or_insert(Record {
            frame,
            push,
            replica,
        });
        match to {
            Some(to) => {
                if to != self.me
                    && let Some(&toward) = self.via.get(&to)
                    && toward != link
                {
                    self.carry(toward, key, Some(to));
                }
            }
            None => {
                self.kept.insert(key, link);
            }
        }
        self.push();
    }

    /// docs/spec/sync/peers.yaml, Carried (custody): with this member's lane down, each of its
    /// records it has not released to push, in counter order up to the first that travels only
    /// with its author, goes to one linked neighbour that takes records, the one it already
    /// hands them to or else the least key, which pushes them in its run; its
    /// own lane's rise hands no more, and a record handed comes back when the neighbour's link
    /// ends or it takes no more.
    pub(super) fn custody(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.lane {
            return Ok(());
        }
        let taking = |open: &Link| open.greeted == Greeted::Held && open.carrier;
        let Some(carrier) = self
            .handed
            .values()
            .copied()
            .find(|link| self.ends.get(link).is_some_and(taking))
            .or_else(|| {
                self.ends
                    .iter()
                    .filter(|(_, open)| taking(open))
                    .min_by_key(|(_, open)| open.peer)
                    .map(|(link, _)| *link)
            })
        else {
            return Ok(());
        };
        let mut handing = Vec::new();
        for (key, _) in self.records.range((
            std::ops::Bound::Excluded((self.me, self.custodied)),
            std::ops::Bound::Included((self.me, Turn::MAX)),
        )) {
            self.counts.custody_visits += 1;
            if self.solo.contains(&key.1) {
                break;
            }
            if !self.pushing.contains(key) && !self.handed.contains_key(&key.1) {
                handing.push(*key);
            }
            self.custodied = key.1;
        }
        if !handing.is_empty() {
            store
                .session()
                .custody(&handing.iter().map(|key| key.1).collect::<Vec<_>>(), &[])?;
        }
        for key in handing {
            self.handed.insert(key.1, carrier);
            self.carry(carrier, key, None);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: a link's `Undecided`, answered for what the far end's
    /// `hello` vector shows it holds, one page at most.
    pub(super) fn undecided(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        mut records: Vec<(u32, Turn)>,
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get(&link) else {
            return Ok(());
        };
        records.retain(|(author, counter)| open.far.get(author).is_some_and(|far| counter <= far));
        records.sort_unstable();
        records.dedup();
        records.truncate(value::Limits::ARRAY_ITEMS);
        for (author, counter) in records {
            self.counts.answer_reads += 1;
            let Some(frame) = store.session().frame(author, counter)? else {
                continue;
            };
            let Some(verdict) = store
                .session()
                .verdict(&frame)?
                .and_then(|decided| told(author, counter, decided))
            else {
                continue;
            };
            let bytes = Message::Verdict(verdict).encode();
            self.counts.answered += 1;
            self.send(link, bytes);
        }
        Ok(())
    }

    /// The records handed over `link` come back: custody walks them again.
    pub(super) fn unhand(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let mut back = Vec::new();
        self.handed.retain(|counter, to| {
            let kept = *to != link;
            if !kept {
                back.push(*counter);
            }
            kept
        });
        if back.is_empty() {
            return Ok(());
        }
        self.custodied = Turn::default();
        store.session().custody(&[], &back)
    }

    /// `author`'s record `counter` is no longer released: the push walk starts at it again.
    pub(super) fn unrelease(&mut self, author: u32, counter: Turn) {
        if let Some(after) = self.released.get_mut(&author) {
            *after = (*after).min(Turn::new(counter.draw, counter.counter.saturating_sub(1)));
        }
    }
}
