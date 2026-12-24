//! docs/spec/runtime/kernel.yaml, Fenced

use std::collections::VecDeque;

use binding::CoreAnswer;
use storage::{EmbeddedStore, Owed, StorageError};

use crate::broken::{Broken, Took};

/// docs/spec/runtime/kernel.yaml, Fenced
pub(crate) enum Receipt {
    Ack {
        client: String,
        mutations: Vec<String>,
    },
    Keep {
        client: String,
        mutations: Vec<String>,
    },
    Clear {
        client: String,
    },
    Answer {
        client: String,
        mutation: String,
        answer: CoreAnswer,
    },
    /// docs/spec/runtime/kernel.yaml, Acked
    Named {
        names: Vec<storage::Named>,
    },
    Flush,
}

impl Receipt {
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) const fn answer(client: String, mutation: String, answer: CoreAnswer) -> Self {
        Self::Answer {
            client,
            mutation,
            answer,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/lifecycle.yaml, Owed
#[derive(Default)]
pub(crate) struct Receipts {
    unwritten: VecDeque<Owed<Receipt>>,
}

impl Receipts {
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owe(&mut self, receipt: Receipt) {
        self.unwritten.push_back(Owed::Fresh(receipt));
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owed(&self) -> bool {
        !self.unwritten.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
    pub(crate) fn write(&mut self, store: &EmbeddedStore, broken: &mut Broken) {
        while let Some(owed) = self.unwritten.pop_front() {
            match broken.step(store, owed, &mut (), |receipt, (), step| {
                written(step, receipt)
            }) {
                Took::Landed(..) => {}
                Took::Owed(owed) | Took::Refused { owed, .. } => {
                    return self.unwritten.push_front(owed);
                }
                Took::Answer(_) | Took::Broke => return,
            }
        }
    }
}

fn written(store: &storage::Step<'_>, receipt: &Receipt) -> Result<(), StorageError> {
    let mutation = store.mutation();
    let held = mutation.receipt();
    match receipt {
        Receipt::Ack { client, mutations } => held.ack(client, mutations),
        Receipt::Keep { client, mutations } => held.keep(client, mutations),
        Receipt::Clear { client } => held.clear(client),
        Receipt::Answer {
            client,
            mutation,
            answer,
        } => crate::handlers::keep(store, client, mutation, answer),
        Receipt::Named { names } => store.fields().named(names),
        Receipt::Flush => held.flush(),
    }
}
