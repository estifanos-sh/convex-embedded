use super::scoped;
use crate::keyspace::session::{Chain, Signature, Turn};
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
    pub fn stamped(&self, counter: Turn, push: bool) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.session_stamped(counter, push))
    }

    /// docs/spec/sync/peers.yaml, Stamp: the frame this store's queued record committed at
    /// `commit_seq` as record `counter` of its writer took, the writer's draw kept.
    pub fn framed(&self, commit_seq: i64, counter: u64) -> Result<Turn, StorageError> {
        self.store
            .read(|txn| txn.session_framed(commit_seq, counter))
    }

    /// docs/spec/sync/peers.yaml, Stamp: the frame this store's current writer's record 0 takes.
    pub fn first(&self) -> Result<Turn, StorageError> {
        self.store.read(|txn| txn.session_turn(0))
    }

    /// docs/spec/sync/peers.yaml, Stamp: this member's last own frame that holds its stamp, as
    /// `(turn, stamp)`, none while it holds none.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn sent(&self) -> Result<Option<(Turn, u64)>, StorageError> {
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

    /// docs/spec/sync/peers.yaml, Stamp: the deployment refused, in its query set at `version`,
    /// the chunk read of each held field `refused` names.
    pub fn refused(
        &self,
        version: u64,
        refused: &mut dyn Iterator<Item = &str>,
    ) -> Result<(), StorageError> {
        self.store.read(|txn| txn.session_refused(version, refused))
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
        counter: Turn,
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
    pub fn custody(&self, handed: &[Turn], back: &[Turn]) -> Result<(), StorageError> {
        let front = self
            .store
            .remote()
            .envelope()
            .after(None)?
            .map(|front| self.framed(front.push.commit_seq, front.push.counter))
            .transpose()?
            .unwrap_or(Turn::MAX);
        let mut custody = self.store.custody.lock();
        *custody = custody.split_off(&front);
        for counter in back {
            custody.remove(counter);
        }
        custody.extend(handed.iter().copied().filter(|counter| *counter >= front));
        Ok(())
    }

    /// The frame `author` wrote at `counter`, as this member holds it.
    pub fn frame(&self, author: u32, counter: Turn) -> Result<Option<Frame>, StorageError> {
        self.store.read(|txn| txn.session_frame(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Link: the frame of `author` this member holds before `before`,
    /// the last in turn order: one seek.
    pub fn before(&self, author: u32, before: Turn) -> Result<Option<Frame>, StorageError> {
        self.store
            .read(|txn| txn.session_frame_before(author, before))
    }

    /// docs/spec/sync/peers.yaml, Link: each author's last turn this member holds.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn vector(&self) -> Result<Vec<(u32, Turn)>, StorageError> {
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
    pub fn signature(&self, author: u32, counter: Turn) -> Result<Option<Signature>, StorageError> {
        self.store
            .read(|txn| txn.session_signature(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Link: `author`'s frames this member holds past `after`, in
    /// turn order, each with the author's chain through it where known.
    pub fn frames(
        &self,
        author: u32,
        after: Turn,
    ) -> Result<Vec<(Frame, Option<Chain>)>, StorageError> {
        self.store.read(|txn| txn.session_frames(author, after))
    }

    /// docs/spec/sync/peers.yaml, Chain: `author`'s chain through its frame `counter`, where
    /// this member holds the frame and knows the chain.
    pub fn chain(&self, author: u32, counter: Turn) -> Result<Option<Chain>, StorageError> {
        self.store.read(|txn| txn.session_chain(author, counter))
    }

    /// docs/spec/sync/peers.yaml, Released: a verdict named `author`'s record `counter` rejected,
    /// signed by its author where `vouch` gives the signature, kept beside the frame; with the
    /// held records the frames it woke placed.
    pub fn retract(
        &self,
        author: u32,
        counter: Turn,
        vouch: Option<&Signature>,
    ) -> Result<(Option<CommitResult>, Vec<crate::PlacedHeld>), StorageError> {
        self.store
            .read(|txn| txn.session_retract(author, counter, vouch))
    }

    /// docs/spec/sync/peers.yaml, Released: the author's signature of the verdict that named its
    /// record `counter` rejected, which this member decided before without it.
    pub fn vouch(&self, author: u32, counter: Turn, vouch: &Signature) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.session_vouch(author, counter, vouch))
    }

    /// docs/spec/sync/peers.yaml, Released: the verdict this member holds of `frame`'s record.
    pub fn verdict(&self, frame: &Frame) -> Result<Option<Decided>, StorageError> {
        self.store.read(|txn| txn.session_verdict(frame))
    }

    /// docs/spec/sync/peers.yaml, Released: the records of other members whose cells this member
    /// still shows unfiled.
    #[expect(
        clippy::redundant_closure_for_method_calls,
        reason = "the method's receiver lifetimes are not general enough for a path"
    )]
    pub fn undecided(&self) -> Result<Vec<(u32, Turn)>, StorageError> {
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
