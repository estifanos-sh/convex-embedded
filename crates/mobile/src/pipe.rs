//! The pipe a platform that reads the core's effects by `core.next` takes them through, each
//! turn's reply queued until it asks, and its inputs given by `core.give`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use binding::{Failure, Settle};
use host::{Answer, Performer, Turn};

use crate::Store;

#[derive(Default)]
struct Queue {
    replies: VecDeque<Vec<u8>>,
    asking: Option<Settle<Option<Vec<u8>>>>,
    failed: Option<Failure>,
    ended: bool,
}

#[derive(Default)]
pub(crate) struct Pipe(Arc<Mutex<Queue>>);

impl Pipe {
    pub(crate) fn performer(&self) -> Piped {
        Piped(Arc::clone(&self.0))
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The performer that queues each turn's reply on the pipe.
pub(crate) struct Piped(Arc<Mutex<Queue>>);

impl Piped {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Performer for Piped {
    fn perform(&mut self, turn: Turn) {
        let Some(reply) = turn.reply(&mut |_| true) else {
            return;
        };
        let mut queue = self.lock();
        match queue.asking.take() {
            Some(asking) => {
                drop(queue);
                asking(Ok(Some(reply)));
            }
            None => queue.replies.push_back(reply),
        }
    }

    fn failed(&mut self, failure: &Failure) {
        let mut queue = self.lock();
        queue.replies.clear();
        queue.failed = Some(failure.clone());
        let asking = queue.asking.take();
        drop(queue);
        if let Some(asking) = asking {
            asking(Err(failure.clone()));
        }
    }
}

impl Drop for Piped {
    fn drop(&mut self) {
        let mut queue = self.lock();
        queue.ended = true;
        let asking = queue.asking.take();
        drop(queue);
        if let Some(asking) = asking {
            asking(Ok(None));
        }
    }
}

impl binding::CorePort for Store {
    fn core_give(&self, inputs: Vec<u8>, settle: Settle<()>) {
        settle(self.host.give_encoded(&inputs));
    }

    fn core_next(&self, settle: Settle<Option<Vec<u8>>>) {
        let mut queue = self.pipe.lock();
        if let Some(failure) = queue.failed.clone() {
            drop(queue);
            return settle(Err(failure));
        }
        if let Some(reply) = queue.replies.pop_front() {
            drop(queue);
            return settle(Ok(Some(reply)));
        }
        if queue.ended {
            drop(queue);
            return settle(Ok(None));
        }
        if queue.asking.is_some() {
            drop(queue);
            return settle(Err(Failure::coded(
                "EMBEDDED_INVARIANT",
                "a core effect reader is already waiting",
            )));
        }
        queue.asking = Some(settle);
    }

    fn transfer_chunk(&self, op: u32, index: u32, settle: Settle<Option<Vec<u8>>>) {
        self.host.call(
            &binding::store_transfer_chunk(op, index),
            Answer::new(Box::new(move |reply| {
                settle(binding::read_store_transfer_chunk(&reply));
            })),
        );
    }

    fn transfer_append(&self, op: u32, piece: Vec<u8>, settle: Settle<()>) {
        self.host.call(
            &binding::store_transfer_append(op, &piece),
            Answer::new(Box::new(move |reply| {
                settle(binding::read_store_transfer_append(&reply));
            })),
        );
    }
}
