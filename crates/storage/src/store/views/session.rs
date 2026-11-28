use super::scoped;
use crate::keyspace::session::{Chain, Signature};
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

    /// docs/spec/fields/conflicts.yaml, Front: the open session's clock, every frame it stamps
    /// after past it; none while no session is open.
    pub fn stamp(&self) -> Result<Option<u64>, StorageError> {
        self.store
            .read(|txn| Ok(txn.session_head()?.map(|head| head.stamp)))
    }

    /// docs/spec/sync/peers.yaml, Stamp: whether own frame `counter` holds its stamp, stamping
    /// it and the own frames waiting before it where their gates are open, or where `push` is
    /// the push that registers the store.
    pub fn stamped(&self, counter: u64, push: bool) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.session_stamped(counter, push))
    }

    /// docs/spec/sync/peers.yaml, Stamp: this member's last own frame that holds its stamp, as
    /// `(counter, stamp)`, none while it holds none.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn sent(&self) -> Result<Option<(u64, u64)>, StorageError> {
        self.store.read(|txn| txn.session_sent())
    }

    /// docs/spec/fields/conflicts.yaml, Front: the held fields the gate of this member's first
    /// waiting frame waits on, none while no frame waits.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn gate(&self) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.session_gate())
    }

    /// docs/spec/fields/conflicts.yaml, Front: the driver took up the deployment's query set at
    /// `version`, after the landing's commit, the chunks of each held field `current` names
    /// answered there.
    pub fn current(
        &self,
        version: u64,
        current: &mut dyn Iterator<Item = &str>,
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.session_current(version, current)))
    }

    /// docs/spec/fields/conflicts.yaml, Front: a push answer that settled a record of this store
    /// committed at `ts`.
    pub fn registered(&self, ts: u64) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.session_registered(ts)))
    }

    /// docs/spec/sync/peers.yaml, Stamp
    pub fn send(
        &self,
        counter: u64,
        sign: &mut dyn FnMut(&[u8]) -> Signature,
    ) -> Result<Option<Frame>, StorageError> {
        self.store.read(|txn| txn.session_send(counter, sign))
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

    /// docs/spec/mutations/admission.yaml, Asked: this member's records `handed` went to a
    /// neighbour's custody and `back` came back from it; a record stays in custody until it comes
    /// back or the deployment decides it, its outbox entry gone.
    pub fn custody(&self, handed: &[u64], back: &[u64]) -> Result<(), StorageError> {
        let front = self
            .store
            .remote()
            .envelope()
            .after(None)?
            .map_or(u64::MAX, |front| front.push.counter + 1);
        let mut custody = self.store.custody.lock();
        *custody = custody.split_off(&front);
        for counter in back {
            custody.remove(counter);
        }
        custody.extend(handed.iter().copied().filter(|counter| *counter >= front));
        Ok(())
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
    pub fn place(
        &self,
        frames: &[Frame],
        given: &[Given],
        signatures: &[Signature],
    ) -> Result<Placed, StorageError> {
        self.store
            .read(|txn| txn.session_place(frames, given, signatures))
    }

    /// docs/spec/sync/peers.yaml, Signed: the author's signature of its frame `counter`, which
    /// goes with the frame on every link.
    pub fn signature(&self, author: u32, counter: u64) -> Result<Option<Signature>, StorageError> {
        self.store
            .read(|txn| txn.session_signature(author, counter))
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

    /// docs/spec/sync/peers.yaml, Moved: `author`'s rotation moved the record of its frame
    /// `counter` to `moved`, a writer and its record: the held records of it placed here, each
    /// now pending on that record.
    pub fn follow(
        &self,
        author: u32,
        counter: u64,
        moved: (sequence::Writer, u64),
    ) -> Result<Vec<crate::PlacedHeld>, StorageError> {
        self.store
            .read(|txn| txn.session_follow(author, counter, moved))
    }

    /// docs/spec/sync/peers.yaml, Moved: the own frames the store's rotation moved since this
    /// was last asked, `(frame, writer, record)`, for the links to announce once.
    pub fn rotated(&self) -> Result<Vec<(u64, sequence::Writer, u64)>, StorageError> {
        self.store.read(|txn| Ok(txn.session_announce()))
    }

    /// docs/spec/sync/peers.yaml, Released: the verdict this member holds of `frame`'s record,
    /// `(rejected, inserts, moved)`.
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

    /// docs/spec/sync/pages.yaml, Echo: of `inserts`, `(table, minted)`, the rows another member
    /// inserted that this member placed and no pair files yet.
    pub fn unfiled(
        &self,
        inserts: &[(String, String)],
    ) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| txn.session_unfiled(inserts))
    }

    /// docs/spec/sync/pages.yaml, Echo: the rows of `table` another member inserted that this
    /// member placed and no pair files yet.
    pub fn unfiled_in(&self, table: &str) -> Result<Vec<(String, String)>, StorageError> {
        self.store.read(|txn| txn.session_unfiled_in(table))
    }

    /// docs/spec/sync/pages.yaml, Echo: the deployment's answer to a resolve named the hosted id
    /// the replay of another member's record gave each row it inserted, `(table, minted, hosted)`.
    pub fn adopt(
        &self,
        inserts: &[(String, String, String)],
    ) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| txn.session_adopt(inserts))
    }

    /// The field-log rows of frames this member holds that wait on a row it lacks, and the
    /// rows a wait woke since the store opened.
    #[cfg(feature = "counters")]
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
