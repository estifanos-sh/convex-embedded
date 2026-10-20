//! The one queue of what the core hands its host, in the order the core released it: the answers
//! to the host's calls and the effects for its performers. It alone builds a `settle` and a
//! `publish` (`.ast-grep/rules/outbox-only.yml`), so no answer can overtake what was released
//! before it, and no commit is settled before the watches it changed have published.

use std::collections::{BTreeMap, VecDeque};

use binding::{CoreAnswer, CoreEffect, Writer};

#[derive(Default)]
pub(crate) struct Outbox {
    released: Writer,
    /// Each watch that owes an answer, with the commit sequence of the first change it owes one
    /// for.
    owed: BTreeMap<u32, u64>,
    /// The sequences the watches owe, counted: the least is the oldest change any watch owes.
    oldest: BTreeMap<u64, usize>,
    /// The settlements of commits some watch still owes an answer for, in the order of their
    /// sequences.
    held: VecDeque<(u64, u32, CoreAnswer)>,
}

impl Outbox {
    /// Answers the host's call `call`.
    pub(crate) fn settle(&mut self, call: u32, answer: CoreAnswer) {
        CoreEffect::Settle { call, answer }.encode(&mut self.released);
    }

    /// Answers the host's call `call` for a commit at `at`: at once when no watch owes an answer
    /// for it or an earlier change, else once every one has answered.
    pub(crate) fn settle_at(&mut self, call: u32, answer: CoreAnswer, at: u64) {
        if self.oldest.keys().next().is_none_or(|oldest| *oldest > at) {
            self.settle(call, answer);
        } else {
            self.held.push_back((at, call, answer));
        }
    }

    pub(crate) fn effect(&mut self, effect: &CoreEffect) {
        effect.encode(&mut self.released);
    }

    /// The watch owes an answer for the changes from `at` on.
    pub(crate) fn owe(&mut self, watch: u32, at: u64) {
        match self.owed.get(&watch) {
            Some(owed) if *owed <= at => return,
            Some(owed) => self.count(*owed, false),
            None => {}
        }
        self.owed.insert(watch, at);
        self.count(at, true);
    }

    /// The watch answered at or after every change it owed: its publication, if it moved (the
    /// sequence it stands at and its answer, `None` while it loads), leaves first, then every
    /// settlement no watch still precedes.
    pub(crate) fn answer(&mut self, watch: u32, publication: Option<(i64, Option<CoreAnswer>)>) {
        if let Some((at, answer)) = publication {
            CoreEffect::Publish { watch, at, answer }.encode(&mut self.released);
        }
        self.pay(watch);
    }

    /// Publishes the answer of a watch that owes none for any commit: the deployment's result of
    /// its query.
    pub(crate) fn publish(&mut self, watch: u32, at: i64, answer: Option<CoreAnswer>) {
        CoreEffect::Publish { watch, at, answer }.encode(&mut self.released);
    }

    /// The watch owes nothing: it answered, or is gone.
    pub(crate) fn pay(&mut self, watch: u32) {
        if let Some(owed) = self.owed.remove(&watch) {
            self.count(owed, false);
        }
        while let Some((at, ..)) = self.held.front() {
            if self.oldest.keys().next().is_some_and(|oldest| oldest <= at) {
                break;
            }
            let Some((_, call, answer)) = self.held.pop_front() else {
                break;
            };
            self.settle(call, answer);
        }
    }

    fn count(&mut self, at: u64, owing: bool) {
        if owing {
            *self.oldest.entry(at).or_default() += 1;
        } else if let Some(count) = self.oldest.get_mut(&at) {
            *count -= 1;
            if *count == 0 {
                self.oldest.remove(&at);
            }
        }
    }

    /// Everything released since the last exchange, encoded in order.
    pub(crate) fn release(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.released).finish()
    }
}
