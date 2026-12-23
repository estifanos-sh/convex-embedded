//! docs/spec/sync/keys.yaml, Sender

use std::collections::BTreeMap;

use seal::{HANDLE, NONCE, Under};

/// docs/spec/sync/keys.yaml, Sender
#[derive(Default)]
enum Past {
    #[default]
    Idle,
    Asked,
    /// docs/spec/sync/keys.yaml, Anchored
    Answered(u64),
}

/// docs/spec/sync/keys.yaml, Sender
enum Named {
    Until(u64),
    Forged,
}

/// docs/spec/sync/keys.yaml, Sender
#[derive(Default)]
pub(super) struct Unordered {
    read: u64,
    past: Past,
    named: BTreeMap<Under, Named>,
}

impl Unordered {
    /// docs/spec/sync/keys.yaml, Sender
    pub(super) fn meet(&mut self, under: Under) {
        if self.named.contains_key(&under) {
            return;
        }
        let until = self.read + 1;
        if matches!(self.past, Past::Idle) {
            self.read = until;
            self.past = Past::Asked;
        }
        self.named.insert(under, Named::Until(until));
    }

    /// docs/spec/sync/keys.yaml, Sender; docs/spec/sync/sealer.yaml, Asked
    pub(super) fn refused(&mut self) {
        self.past = Past::Idle;
        self.named.retain(|_, named| matches!(named, Named::Forged));
    }

    /// docs/spec/sync/keys.yaml, Sender
    pub(super) fn forged(&self, under: &Under) -> bool {
        matches!(self.named.get(under), Some(Named::Forged))
    }

    /// docs/spec/sync/keys.yaml, Sender
    pub(super) const fn asked(&self) -> Option<u64> {
        match self.past {
            Past::Asked => Some(self.read),
            Past::Idle | Past::Answered(_) => None,
        }
    }

    /// docs/spec/sync/keys.yaml, Sender
    pub(super) fn answered(&mut self, read: u64, length: u64) -> bool {
        let answers = self.asked() == Some(read);
        if answers {
            self.past = Past::Answered(length);
        }
        answers
    }

    /// docs/spec/sync/keys.yaml, Sender, Anchored
    pub(super) fn verified(&mut self, newest: Option<u32>, length: u64) {
        if let Some(newest) = newest {
            self.named = match newest.checked_add(1) {
                Some(generation) => self.named.split_off(&Under {
                    generation,
                    handle: [0; HANDLE],
                    nonce: [0; NONCE],
                }),
                None => BTreeMap::new(),
            };
        }
        if !matches!(self.past, Past::Answered(answered) if length >= answered) {
            return;
        }
        let mut waits = false;
        for named in self.named.values_mut() {
            match named {
                Named::Until(until) if *until <= self.read => *named = Named::Forged,
                Named::Until(_) => waits = true,
                Named::Forged => {}
            }
        }
        self.past = if waits {
            self.read += 1;
            Past::Asked
        } else {
            Past::Idle
        };
    }
}
