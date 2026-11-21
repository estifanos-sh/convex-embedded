use super::scoped;
use crate::keyspace::session::Chain;
use crate::push::Frame;
use crate::store::StorageError;
use crate::store::session::{Decided, Given, Placed};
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

    /// docs/spec/sync/peers.yaml, Tree: the generation of this member's next link note, a stamp
    /// of its clock, so a note made after a restart replaces each one made before it.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn note(&self) -> Result<u64, StorageError> {
        self.store.read(|txn| txn.session_note())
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
    pub fn place(&self, frames: &[Frame], given: &[Given]) -> Result<Placed, StorageError> {
        self.store.read(|txn| txn.session_place(frames, given))
    }

    /// docs/spec/sync/peers.yaml, Link: `author`'s frames this member holds past `after`, in
    /// counter order, each with the author's chain through it where known.
    pub fn frames(
        &self,
        author: u32,
        after: u64,
    ) -> Result<Vec<(Frame, Option<Chain>)>, StorageError> {
        self.store.read(|txn| txn.session_frames(author, after))
    }

    /// docs/spec/sync/peers.yaml, Chain: `author`'s chain through its frame `counter`, where
    /// this member holds the frame and knows the chain.
    pub fn chain(&self, author: u32, counter: u64) -> Result<Option<Chain>, StorageError> {
        self.store.read(|txn| txn.session_chain(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Released: `author`'s verdict frame named its record `counter`
    /// rejected.
    pub fn retract(&self, author: u32, counter: u64) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| txn.session_retract(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Released: the verdict this member holds of `frame`'s record,
    /// `(rejected, inserts)`.
    pub fn verdict(&self, frame: &Frame) -> Result<Option<Decided>, StorageError> {
        self.store.read(|txn| txn.session_verdict(frame))
    }

    /// docs/spec/sync/peers.yaml, Released: the records of other members whose cells this member
    /// still shows unfiled.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn undecided(&self) -> Result<Vec<(u32, u64)>, StorageError> {
        self.store.read(|txn| txn.session_undecided())
    }

    /// docs/spec/sync/peers.yaml, Placed: an author's verdict frame named the hosted id its
    /// record's run gave each row it inserted, `(table, minted, hosted)`.
    pub fn adopt(
        &self,
        inserts: &[(String, String, String)],
    ) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| txn.session_adopt(inserts))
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

    /// Every cell, `(table, row, field)`, with the ranks it names, the one it shows first.
    #[cfg(feature = "bench")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn ranks(&self) -> Result<Vec<crate::store::Ranked>, StorageError> {
        self.store.read(|txn| txn.session_ranks())
    }

    /// The cells the writes of `author` still hold.
    #[cfg(feature = "bench")]
    pub fn held(&self, author: u32) -> Result<usize, StorageError> {
        self.store.read(|txn| txn.session_held(author))
    }

    /// The field-log rows of frames this member holds that wait on a row it lacks, and the
    /// rows a wait woke since the store opened.
    #[cfg(feature = "bench")]
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn waiting(&self) -> Result<(usize, u64), StorageError> {
        self.store.read(|txn| txn.session_waiting())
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
