//! docs/spec/fields/log.yaml

use std::collections::{BTreeMap, VecDeque};

use rustc_hash::FxHashMap;
use sequence::Writer;
use sequence::fold::{Fold, Frontier};
use value::Value;

use super::typed::argument;
use crate::error::StorageError;
use crate::fields::{Logged, engine};

/// docs/spec/fields/merge.yaml, Ready; docs/spec/sync/reclaim.yaml, Cost
#[derive(Default)]
pub(super) struct Parked {
    on: FxHashMap<Writer, BTreeMap<u64, Vec<Logged>>>,
    pub(super) behind: FxHashMap<Writer, VecDeque<Logged>>,
    settled: VecDeque<Logged>,
    held: VecDeque<Logged>,
    pub(super) retried: u64,
    pub(super) walked: u64,
}

impl Parked {
    pub(super) fn offer(
        &mut self,
        fold: &mut Fold,
        logged: Logged,
        reader: &Writer,
    ) -> Result<(), StorageError> {
        match self.behind.get_mut(&logged.dot().0) {
            Some(queue) => {
                queue.push_back(logged);
                Ok(())
            }
            None => self.place(fold, logged, reader),
        }
    }

    pub(super) fn drain(&mut self, fold: &mut Fold, reader: &Writer) -> Result<(), StorageError> {
        while let Some(logged) = self.settled.pop_front().or_else(|| self.held.pop_front()) {
            self.retried += 1;
            self.place(fold, logged, reader)?;
        }
        Ok(())
    }

    fn place(
        &mut self,
        fold: &mut Fold,
        logged: Logged,
        reader: &Writer,
    ) -> Result<(), StorageError> {
        let writer = logged.dot().0;
        let mut next = Some(logged);
        while let Some(logged) = next {
            let lacked = match &logged {
                Logged::Settled(row, bound) => fold.lacks(row, bound),
                Logged::Held(row, _) => fold.lacks(row, &Frontier::default()),
                Logged::Spent(..) => None,
            };
            if let Some((by, counter)) = lacked {
                let on = self.on.entry(by).or_default();
                on.entry(counter).or_default().push(logged);
                self.behind.entry(writer).or_default();
                return Ok(());
            }
            match &logged {
                Logged::Settled(row, _) => fold.apply(row),
                Logged::Held(row, second) => fold.restore_either(row, second, reader),
                Logged::Spent(by, counter) => fold.spend(by, *counter),
            }
            .map_err(engine)?;
            self.wake(writer, logged.dot().1);
            next = self.behind.get_mut(&writer).and_then(VecDeque::pop_front);
        }
        self.behind.remove(&writer);
        Ok(())
    }

    fn wake(&mut self, writer: Writer, counter: u64) {
        let Some(on) = self.on.get_mut(&writer) else {
            return;
        };
        self.walked += 1;
        while let Some(entry) = on.first_entry().filter(|entry| *entry.key() <= counter) {
            self.walked += 1;
            for logged in entry.remove() {
                match logged {
                    Logged::Held(_, _) => self.held.push_back(logged),
                    Logged::Settled(..) | Logged::Spent(..) => self.settled.push_back(logged),
                }
            }
        }
        if on.is_empty() {
            self.on.remove(&writer);
        }
    }
}

/// docs/spec/fields/base.yaml, Declared
pub(super) fn declared(
    client: Option<(crate::Handed, &Value)>,
    value: &Value,
    shown: u64,
) -> Option<(Option<String>, Option<u64>)> {
    let Some((at, args)) = client else {
        return Some((None, None));
    };
    let argument = argument(args, &|arg| arg == value);
    // docs/spec/fields/base.yaml, Restart
    if argument.is_some() && at == crate::Handed::Lost {
        return None;
    }
    let handed = at
        .at()
        .filter(|_| argument.is_some())
        .map(|at| at.min(shown));
    Some((argument, handed))
}
