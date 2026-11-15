//! The one queue of what the core hands its host, in the order the core released it: the answers
//! to the host's calls and the effects for its performers. It alone builds a `settle` and a
//! `publish` (`.ast-grep/rules/outbox-only.yml`), so no answer can overtake what was released
//! before it, and no commit is settled before the watches it changed have published. It is not
//! the store's outbox of unsent writes (`crates/storage/src/outbox.rs`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use binding::{CallRequest, CoreAnswer, CoreEffect, Writer};
use storage::EmbeddedStore;

use crate::edits;
use crate::fan::Fan;
use crate::journal::REPLAYED;

/// Where a settled commit was made: in the device's store, or on the deployment, which answered it.
pub(crate) enum On {
    Device(Option<String>),
    Deployment,
}

#[derive(Default)]
pub struct Outbox {
    /// The store whose landing a release names, none for an outbox no core holds.
    store: Option<Arc<EmbeddedStore>>,
    released: Writer<'static>,
    /// docs/spec/queries/watches.yaml, Landed: the answers a turn released, and the settlements
    /// behind them, which leave at a turn's end once no watch owes a run.
    waiting: Writer<'static>,
    holding: bool,
    /// The answer each watch of the core's own found for its call, by watch, settled with the
    /// answers that wait; a run again before then replaces it, and one that loads withdraws it.
    found: BTreeMap<u32, (u32, CoreAnswer)>,
    /// The landing the last `landed` effect named.
    stamped: Option<u64>,
    /// Each watch that owes an answer, with the commit sequence of the first change it owes one
    /// for.
    owed: BTreeMap<u32, u64>,
    /// The sequences the watches owe, counted: the least is the oldest change any watch owes.
    oldest: BTreeMap<u64, usize>,
    /// The settlements of commits some watch still owes an answer for, in the order of their
    /// sequences.
    held: VecDeque<(u64, u32, CoreAnswer, On)>,
    pushed: BTreeMap<String, bool>,
    /// docs/spec/storage/end.md, Watches
    replays: BTreeMap<String, (u32, CoreAnswer)>,
    /// The core's own watches whose first answer settles a query call, by the watch, with the call.
    firsts: BTreeMap<u32, u32>,
    /// The core's own watches that answered their call, which the core lets go of.
    answered: Vec<u32>,
    /// The host's subscribers of each watch, whom its publications reach.
    pub(crate) fan: Fan,
    /// The calls whose settlement the scope waits for (`scope.rs`), and those settled since asked.
    tracked: BTreeSet<u32>,
    ended: Vec<u32>,
    joined: BTreeMap<u32, Vec<(u32, CallRequest)>>,
    unjoined: Vec<(u32, CallRequest)>,
}

impl Outbox {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store: Some(store),
            ..Self::default()
        }
    }

    /// docs/spec/queries/watches.yaml, Landed: an answer, or a settlement behind one, waits for
    /// the turn's end.
    fn hand(&mut self, effect: &CoreEffect, answers: bool) {
        if answers || self.holding {
            effect.encode(&mut self.waiting);
            self.holding = true;
        } else {
            effect.encode(&mut self.released);
        }
    }

    fn stamp(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        let mut read = Err(storage::StorageError::Ended);
        let ran = store.job(&mut |store| read = store.fields().landed());
        let Ok(landed) = ran.and(read) else {
            return;
        };
        if self.stamped != Some(landed) {
            self.stamped = Some(landed);
            CoreEffect::Landed {
                at: i64::try_from(landed).unwrap_or(i64::MAX),
            }
            .encode(&mut self.released);
        }
    }

    /// docs/spec/queries/watches.yaml, Landed: at a turn's end where no watch owes a run, what
    /// waited leaves behind the landing the store stands at, every answer of one version of it.
    pub(crate) fn flush(&mut self) {
        if !self.holding || !self.owed.is_empty() {
            return;
        }
        self.holding = false;
        self.stamp();
        let waiting = std::mem::take(&mut self.waiting).finish();
        self.released.raw(&waiting);
        for (watch, (call, answer)) in std::mem::take(&mut self.found) {
            self.firsts.remove(&watch);
            self.answered.push(watch);
            self.settle(call, answer);
        }
    }

    /// Answers the host's call `call`. The core's own replay of an input is answered to no host:
    /// a refusal of one is traced.
    pub fn settle(&mut self, call: u32, answer: CoreAnswer) {
        if call == REPLAYED {
            if let CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure } = answer {
                CoreEffect::Trace {
                    span: "store.reopen".to_owned(),
                    error: failure.message,
                }
                .encode(&mut self.released);
            }
            return;
        }
        if self.tracked.remove(&call) {
            self.ended.push(call);
        }
        if let Some(joined) = self.joined.remove(&call) {
            if matches!(answer, CoreAnswer::Left) {
                self.unjoined.extend(joined);
            } else {
                for (replay, _) in joined {
                    let settle = CoreEffect::Settle {
                        call: replay,
                        answer: answer.clone(),
                    };
                    self.hand(&settle, false);
                }
            }
        }
        self.hand(&CoreEffect::Settle { call, answer }, false);
    }

    pub(crate) fn join(&mut self, original: u32, call: u32, request: CallRequest) {
        self.joined
            .entry(original)
            .or_default()
            .push((call, request));
    }

    pub(crate) fn unjoined(&mut self) -> Vec<(u32, CallRequest)> {
        std::mem::take(&mut self.unjoined)
    }

    /// The scope waits for the settlement of `call`.
    pub(crate) fn track(&mut self, call: u32) {
        self.tracked.insert(call);
    }

    /// The tracked calls settled since the last ask.
    pub(crate) fn ended(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.ended)
    }

    /// Answers the host's call `call` for a commit at `at` made `on` the device or the
    /// deployment: at once when no watch owes an answer for it or an earlier change, else once
    /// every one has answered.
    pub(crate) fn settle_at(&mut self, call: u32, answer: CoreAnswer, at: u64, on: On) {
        if self.oldest.keys().next().is_none_or(|oldest| *oldest > at) {
            self.settle(call, answer);
        } else {
            if let On::Device(Some(mutation)) = &on {
                self.pushed.insert(mutation.clone(), false);
            }
            self.held.push_back((at, call, answer, on));
        }
    }

    pub fn effect(&mut self, effect: &CoreEffect) {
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
            self.publish(watch, at, answer);
        }
        self.pay(watch);
    }

    /// Publishes the answer of a watch that owes none for any commit: the deployment's result of
    /// its query. A watch of the core's own settles its call with its first answer instead
    /// (docs/spec/queries/watches.yaml, Shared).
    pub(crate) fn publish(&mut self, watch: u32, at: i64, answer: Option<CoreAnswer>) {
        if let Some(call) = self.firsts.get(&watch).copied() {
            match answer {
                Some(answer) => {
                    self.found.insert(watch, (call, answer));
                    self.holding = true;
                }
                None => {
                    self.found.remove(&watch);
                }
            }
            return;
        }
        let Some((subscribers, held)) = self.fan.reach(watch) else {
            return;
        };
        let edits = match (held, &answer) {
            (Some(previous), Some(CoreAnswer::Returned { value })) => {
                edits::between(previous, value)
            }
            _ => None,
        };
        let (answer, edited, edits, puts) = match edits {
            Some((edits, puts)) => (None, answer, Some(edits), Some(puts)),
            None => (answer, None, None, None),
        };
        let effect = CoreEffect::Publish {
            watch,
            subscribers,
            at,
            answer,
            edits,
            puts,
        };
        self.hand(&effect, true);
        if let CoreEffect::Publish { answer, .. } = effect {
            self.fan.published(watch, at, answer.or(edited));
        }
    }

    /// Hands `subscriber`, which just joined a watch or holds no answer of it
    /// (docs/spec/queries/watches.yaml, Unheld), the answer that watch last published.
    pub(crate) fn joined(&mut self, subscriber: u32) {
        if let Some((watch, at, answer)) = self.fan.held(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: Some(answer),
                edits: None,
                puts: None,
            };
            self.hand(&effect, true);
        }
    }

    /// Hands `subscriber` loading in place of the store's answer of a watch that reads the
    /// deployment's copy from now on (docs/spec/queries/watches.yaml, Joined; Principle 4).
    pub(crate) fn rescoped(&mut self, subscriber: u32) {
        if let Some((watch, at)) = self.fan.forget(subscriber) {
            let effect = CoreEffect::Publish {
                watch,
                subscribers: vec![subscriber],
                at,
                answer: None,
                edits: None,
                puts: None,
            };
            self.hand(&effect, true);
        }
    }

    /// The core's own watch `watch` answers the query call `call` with its first answer.
    pub(crate) fn first(&mut self, watch: u32, call: u32) {
        self.firsts.insert(watch, call);
    }

    /// The core's own watches that answered their calls since the last ask.
    pub(crate) fn answered(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.answered)
    }

    /// The core's own watch answering `call`, which no longer waits for it.
    pub(crate) fn abandon(&mut self, call: u32) -> Option<u32> {
        let watch = self
            .firsts
            .iter()
            .find_map(|(watch, waiting)| (*waiting == call).then_some(*watch))?;
        self.firsts.remove(&watch);
        self.found.remove(&watch);
        Some(watch)
    }

    /// Lets go of every watch of the core's own, with the call each still owes an answer.
    pub(crate) fn carry_firsts(&mut self) -> BTreeMap<u32, u32> {
        self.found.clear();
        std::mem::take(&mut self.firsts)
    }

    /// Answers every call a watch of the core's own still owes with `answer`: the store closes.
    /// Answers those watches, which the core lets go of.
    pub(crate) fn end_firsts(&mut self, answer: &CoreAnswer) -> Vec<u32> {
        self.found.clear();
        let firsts = std::mem::take(&mut self.firsts);
        for call in firsts.values() {
            self.settle(*call, answer.clone());
        }
        firsts.into_keys().collect()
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
            let Some((_, call, answer, on)) = self.held.pop_front() else {
                break;
            };
            if let On::Device(Some(mutation)) = on {
                self.pushed.remove(&mutation);
            }
            self.settle(call, answer);
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn pay_all(&mut self, ended: &CoreAnswer) {
        self.lose(ended);
        self.end_replays(ended);
        self.owed.clear();
        self.oldest.clear();
        self.pushed.clear();
        while let Some((_, call, answer, _)) = self.held.pop_front() {
            self.settle(call, answer);
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn lose(&mut self, ended: &CoreAnswer) {
        let held = std::mem::take(&mut self.held);
        for (at, call, mut answer, on) in held {
            match &on {
                On::Device(Some(mutation)) if self.pushed.get(mutation) == Some(&false) => {
                    self.pushed.remove(mutation);
                    self.replays.insert(mutation.clone(), (call, answer));
                    continue;
                }
                On::Device(None) => answer.clone_from(ended),
                On::Device(Some(_)) | On::Deployment => {}
            }
            self.held.push_back((at, call, answer, on));
        }
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn replayed(&mut self, mutation: &str, refusal: Option<CoreAnswer>, at: u64) {
        if let Some(settled) = self.pushed.get_mut(mutation) {
            *settled = true;
        }
        if let Some((call, answer)) = self.replays.remove(mutation) {
            self.settle_at(call, refusal.unwrap_or(answer), at, On::Deployment);
        }
    }

    pub(crate) fn end_replays(&mut self, ended: &CoreAnswer) {
        for (call, _) in std::mem::take(&mut self.replays).into_values() {
            self.settle(call, ended.clone());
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
    #[must_use]
    pub fn release(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.released).finish()
    }
}
