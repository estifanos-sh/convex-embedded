use super::scoped;
use crate::push::Frame;
use crate::store::StorageError;
use crate::store::session::Placed;
use crate::types::CommitResult;

scoped! {
    /// A session this store shares effects in (docs/spec/sync/peers.yaml, Effects): while one is
    /// open, each queuing commit writes its record's frame; `send` stamps one, `place` places
    /// other members', `retract` and `close` take them back off (`store/session.rs`).
    Session
}

impl Session<'_> {
    /// Opens a session in which this member is `me`, the index its frames carry.
    pub fn open(&self, me: u32) -> Result<(), StorageError> {
        self.store.read(|txn| txn.session_open(me))
    }

    /// This member's index while a session is open.
    pub fn member(&self) -> Result<Option<u32>, StorageError> {
        self.store
            .read(|txn| Ok(txn.session_head()?.map(|head| head.me)))
    }

    /// docs/spec/sync/peers.yaml, Stamp
    pub fn send(&self, counter: u64) -> Result<Option<Frame>, StorageError> {
        self.store.read(|txn| txn.session_send(counter))
    }

    /// The frame `author` wrote at `counter`, as this member holds it.
    pub fn frame(&self, author: u32, counter: u64) -> Result<Option<Frame>, StorageError> {
        self.store.read(|txn| txn.session_frame(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Link: each author's last counter this member holds.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn vector(&self) -> Result<Vec<(u32, u64)>, StorageError> {
        self.store.read(|txn| txn.session_vector())
    }

    /// docs/spec/sync/peers.yaml, Placed
    pub fn place(&self, frames: &[Frame]) -> Result<Placed, StorageError> {
        self.store.read(|txn| txn.session_place(frames))
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s verdict frame named its record `counter`
    /// rejected.
    pub fn retract(&self, author: u32, counter: u64) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| txn.session_retract(author, counter))
    }

    /// The writes the member holds as cells of a row no placement has created.
    #[cfg(feature = "bench")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn unplaced(&self) -> Result<usize, StorageError> {
        self.store.read(|txn| txn.session_unplaced())
    }

    /// The cells the writes of `author` still hold.
    #[cfg(feature = "bench")]
    pub fn held(&self, author: u32) -> Result<usize, StorageError> {
        self.store.read(|txn| txn.session_held(author))
    }

    /// docs/spec/sync/peers.yaml, Closed
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn close(&self) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| txn.session_close())
    }
}
