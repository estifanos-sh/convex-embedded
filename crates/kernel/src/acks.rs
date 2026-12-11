//! docs/spec/runtime/kernel.yaml, Acked

use std::collections::BTreeMap;

/// docs/spec/runtime/kernel.yaml, Acked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Acked,
    /// docs/spec/runtime/kernel.yaml, Acked
    Closed,
}

#[derive(Debug, Default)]
pub(crate) struct Acks {
    acked: BTreeMap<u32, u64>,
    /// docs/spec/runtime/kernel.yaml, Acked
    counts: BTreeMap<u64, u32>,
}

impl Acks {
    /// docs/spec/runtime/kernel.yaml, Acked
    #[must_use]
    pub(crate) fn floor(&self) -> Option<u64> {
        self.counts.keys().next().copied()
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) fn ack(&mut self, client: u32, token: u64) -> Token {
        if self.floor().is_some_and(|floor| token < floor) {
            return Token::Closed;
        }
        match self.acked.get(&client).copied() {
            Some(held) if held >= token => return Token::Acked,
            Some(held) => self.drop_count(held),
            None => {}
        }
        self.acked.insert(client, token);
        *self.counts.entry(token).or_default() += 1;
        Token::Acked
    }

    /// docs/spec/runtime/kernel.yaml, Acked
    pub(crate) fn leave(&mut self, client: u32) {
        if let Some(held) = self.acked.remove(&client) {
            self.drop_count(held);
        }
    }

    fn drop_count(&mut self, sequence: u64) {
        if let Some(count) = self.counts.get_mut(&sequence) {
            *count -= 1;
            if *count == 0 {
                self.counts.remove(&sequence);
            }
        }
    }
}
