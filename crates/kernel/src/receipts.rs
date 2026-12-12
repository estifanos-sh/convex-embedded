//! docs/spec/runtime/kernel.yaml, Fenced

use std::collections::VecDeque;

use binding::CoreAnswer;
use storage::{EmbeddedStore, StorageError};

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
    Floor {
        floor: Option<u64>,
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

/// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
#[derive(Default)]
pub(crate) struct Receipts {
    unwritten: VecDeque<Receipt>,
}

impl Receipts {
    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owe(&mut self, receipt: Receipt) {
        self.unwritten.push_back(receipt);
    }

    /// docs/spec/runtime/kernel.yaml, Fenced
    pub(crate) fn owed(&self) -> bool {
        !self.unwritten.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Fenced; docs/spec/storage/end.md, Failed
    pub(crate) fn write(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        while let Some(receipt) = self.unwritten.front() {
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
                Receipt::Floor { floor } => store.fields().floor(*floor),
                Receipt::Flush => held.flush(),
            }?;
            self.unwritten.pop_front();
        }
        Ok(())
    }
}
