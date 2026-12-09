//! What the store answers and the session admits: queued records, answers landed, and the standing of each held record.

use super::{
    BTreeMap, BTreeSet, EmbeddedStore, Key, Links, Proof, Push, Record, Replica, Stands, Stood,
    StorageError, Turn, Verdict, travels,
};

impl Links {
    /// This member queued its record `counter`, `push` as its outbox holds it: its frame goes to
    /// every tree link that lacks it once it holds its stamp (Stamp). Answers false while the
    /// frame waits on its gate, unsent, so the record is offered again.
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        counter: Turn,
        push: Push,
    ) -> Result<bool, StorageError> {
        if !store.session().stamped(counter, false)? {
            return Ok(false);
        }
        // docs/spec/storage/durability.md, Marker
        store.replica().arm()?;
        let seed = &self.seed;
        let Some(frame) = store
            .session()
            .send(counter, &mut |bytes| seed.framed(bytes))?
        else {
            return Ok(true);
        };
        let replica = Replica {
            id: store.replica().id()?,
            root: store.replica().root()?,
        };
        let held = self.held.entry(self.me).or_default();
        if frame.turn() >= held.0 {
            *held = (frame.turn(), frame.stamp);
            self.epoch += 1;
        }
        self.forward(store, &frame, None)?;
        let on = store.fields().stands(&push)?;
        if on.is_some() {
            self.solo.insert(counter);
        }
        let rest = store.fields().held_resting(&push.held)?;
        self.stand(counter, Stood { on, rest });
        if !travels(&push) || push.fields.iter().any(|field| field.expected.is_some()) {
            self.solo.insert(counter);
        }
        self.records.insert(
            (self.me, counter),
            Record {
                frame,
                push,
                replica,
            },
        );
        self.custody(store)?;
        self.push();
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Return: the store answered rows of other members, or landed
    /// the field an own record was written before, so each own record that stood on one may go,
    /// or stands on the rows its landing made.
    pub fn answered(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let answers = store.fields().answers()?;
        let landed = self.landed(store)?;
        let due: BTreeSet<Turn> = if std::mem::take(&mut self.restand) {
            self.standing.clone()
        } else {
            let mut due = BTreeSet::new();
            for on in answers {
                due.extend(
                    self.rows
                        .range((on, Turn::default())..=(on, Turn::MAX))
                        .map(|(_, counter)| *counter),
                );
            }
            for (author, through) in &self.admitted {
                due.extend(
                    self.rests
                        .range(
                            ((*author, Turn::default()), Turn::default())
                                ..=((*author, *through), Turn::MAX),
                        )
                        .map(|(_, counter)| *counter),
                );
            }
            due.extend(landed);
            due
        };
        let mut freed = false;
        for counter in due {
            self.counts.answer_visits += 1;
            let on = match self.records.get(&(self.me, counter)) {
                Some(record) => Stood {
                    on: store.fields().stands(&record.push)?,
                    rest: store.fields().held_resting(&record.push.held)?,
                },
                None => Stood::default(),
            };
            self.unstand(counter);
            freed |= on.on.is_none() && on.rest.is_none();
            self.stand(counter, on);
        }
        if freed {
            self.push();
        }
        Ok(())
    }

    /// The own records standing on their field's landing whose field landed, or was let go,
    /// from the least on, each holding the push its landing rewrote (docs/spec/fields/log.yaml,
    /// Unlanded): a landing is looked at only for the least such record, which holds back every
    /// later one, so an input costs one look while it waits (docs/spec/principles.yaml, Cost).
    pub(super) fn landed(&mut self, store: &EmbeddedStore) -> Result<Vec<Turn>, StorageError> {
        let mut landed = Vec::new();
        while let Some(&counter) = self.landing.first() {
            self.counts.answer_visits += 1;
            let Some(record) = self.records.get_mut(&(self.me, counter)) else {
                self.unstand(counter);
                self.landing.remove(&counter);
                continue;
            };
            if store.fields().landing(&record.push)? {
                break;
            }
            if let Some(push) = store.remote().envelope().push(&record.push.mutation_id)? {
                record.push = push;
            }
            self.landing.remove(&counter);
            landed.push(counter);
        }
        Ok(landed)
    }

    /// Own record `counter` stands on what `stood` names, or on nothing.
    pub(super) fn stand(&mut self, counter: Turn, stood: Stood) {
        if stood.on.is_none() && stood.rest.is_none() {
            return;
        }
        self.standing.insert(counter);
        match stood.on {
            Some(Stands::Row(author, turn)) => {
                self.rows.insert(((author, turn), counter));
            }
            Some(Stands::Unlanded) => {
                self.landing.insert(counter);
            }
            None => {}
        }
        if let Some(rest) = stood.rest {
            self.rests.insert((rest, counter));
        }
        self.waiting.insert(counter, stood);
    }

    /// Own record `counter` stands on nothing.
    pub(super) fn unstand(&mut self, counter: Turn) {
        self.standing.remove(&counter);
        self.unwait(counter);
    }

    pub(super) fn unwait(&mut self, counter: Turn) {
        let Some(stood) = self.waiting.remove(&counter) else {
            return;
        };
        match stood.on {
            Some(Stands::Row(author, turn)) => {
                self.rows.remove(&((author, turn), counter));
            }
            Some(Stands::Unlanded) => {
                self.landing.remove(&counter);
            }
            None => {}
        }
        if let Some(rest) = stood.rest {
            self.rests.remove(&(rest, counter));
        }
    }

    /// docs/spec/sync/peers.yaml, Signed: the directory's key of each author index, this end's
    /// own included, as the directory last answered them.
    pub fn listed(&mut self, signers: BTreeMap<u32, Key>) {
        self.signers = signers;
        self.signers.insert(self.me, self.key);
    }

    /// The deployment admitted `author`'s records through `counter`.
    pub fn admitted(&mut self, author: u32, counter: Turn) {
        if !self.admit(author, counter) {
            return;
        }
        self.announce(author, counter, None);
        self.push();
    }

    /// Notes the admission of `author`'s records through `counter` for every link but `from`.
    pub(super) fn announce(&mut self, author: u32, counter: Turn, from: Option<u32>) {
        let told = self.told.entry(author).or_insert((counter, from));
        if told.0 < counter {
            *told = (counter, from);
        } else if told.0 == counter && told.1 != from {
            told.1 = None;
        }
    }

    /// The deployment decided this member's record `counter`: its verdict goes to the session.
    pub fn settled(
        &mut self,
        store: &EmbeddedStore,
        counter: Turn,
        rejected: bool,
        inserts: Vec<(String, String, String)>,
    ) -> Result<(), StorageError> {
        let proof =
            rejected.then(|| Proof::Signed(self.seed.said(&Verdict::statement(self.me, counter))));
        let verdict = Verdict {
            author: self.me,
            counter,
            rejected,
            inserts,
            proof,
        };
        self.verdict(store, verdict, None)?;
        self.admitted(self.me, counter);
        Ok(())
    }
}
