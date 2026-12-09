//! The link machine (docs/spec/sync/peers.yaml, Link, Tree, Chain, Carried, Return, Held): one
//! session's links to its other members, advanced by its host's inputs (a link opened, bytes
//! arrived, a link takes bytes again, a link ended, the lane to the deployment rose or fell, a
//! record was queued, admitted or decided) and answering with effects (bytes for a link, a
//! refusal, a record to push, rows placement held), over the store's session. It keeps no timer:
//! every wait is a state an input ends (Principle 3).
//!
//! - `hello` carries the end's vector with each author's chain and the tip of each keyring it
//!   holds; the deployment's admissions as it heard them and the link notes it holds follow it;
//!   a keyring that moves is told again, and each end answers tips with the key records the far
//!   end lacks;
//! - an end takes each author's frames over one link, its upstream for the author, which it
//!   chooses alone: the tree's way toward the author, or for an author who left the tree
//!   neighbour that holds the most of it; a switch is answered, so the old link's frames land
//!   before the new one streams;
//! - each frame carries a barrier, what precedes it that the far end is not known to hold, and
//!   the far end places it once it holds them; frames queued for a link that does not
//!   take bytes coalesce, each only under the end's own later frame with the same barrier;
//! - a record to push crosses a link only by need, or by custody while its author's lane is
//!   down, in format (a);
//! - a record waits to be pushed for its insert dependencies, until each is admitted, or its
//!   record arrives and is admitted, or a note names its author and its author leaves the link
//!   set.
//! - a device the account log removed leaves every session: its links close `identity`, notes
//!   naming it are dropped and its frames and records are taken from no one.

pub mod fingers;
mod forward;
mod inbound;
mod intake;
mod messages;
mod reach;
pub mod room;
pub mod senders;
mod tree;
pub mod wire;

use std::collections::{BTreeMap, BTreeSet};

use endpoint::peer::{Event, Fault, Hello};
use rustc_hash::FxHashMap;
use storage::push::{Frame, Image, Push};
use storage::{Decided, EmbeddedStore, Given, Prior, Signature, Stands, StorageError, Turn};

use self::inbound::{Inbound, Next};
use self::tree::Key;
use self::wire::{Entry, Message, Note, Proof, Records, Replica, Tip, Verdict};

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Bytes for a link's stream, in order.
    Send { link: u32, bytes: Vec<u8> },
    /// What the machine decided of a link's life (`endpoint::peer`): its far end's `hello` held,
    /// or the link refused or closed, which the machine let go of as it decided (`Links::ended`).
    Link { link: u32, event: Event },
    /// Push `author`'s record `counter` to the deployment now: this member's own from its outbox,
    /// another member's as carried.
    Push { author: u32, counter: Turn },
    /// docs/spec/sync/peers.yaml, Held: placement wrote these rows, `(table, id)`, which the
    /// watches holding them hold again by the placed rows' fingerprints.
    Held { rows: Vec<(String, String)> },
    /// docs/spec/sync/pages.yaml, Echo: a link's verdict named the hosted ids of these rows
    /// another member inserted and this member placed, `(table, minted)`; only the deployment's
    /// answer to a resolve files a pair.
    Resolve { inserts: Vec<(String, String)> },
    /// docs/spec/sync/peers.yaml, Released: placement filed these held records in their fields,
    /// each pending until its author's push is decided.
    Filed { held: Vec<storage::PlacedHeld> },
    /// docs/spec/sync/peers.yaml, Keyrings: the keyrings the far end of `link` holds, which this
    /// end answers with the key records it lacks, and with its own tips where the far end holds
    /// what this end lacks and `reply` is false.
    Tips {
        link: u32,
        tips: Vec<Tip>,
        reply: bool,
    },
    /// docs/spec/sync/peers.yaml, Keyrings: key records `link` brought, which this end verifies as
    /// it does the deployment's answers of them, and the sender ranges it answers.
    Keys { link: u32, records: Vec<Records> },
}

/// What the machine counted, for the gates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bytes: u64,
    pub messages: u64,
    pub hellos: u64,
    pub hello_bytes: u64,
    pub frames: u64,
    pub frame_bytes: u64,
    /// Frames that arrived already held.
    pub duplicates: u64,
    /// Frames that arrived over a link this end does not hold in its tree.
    pub off_tree: u64,
    /// Frames a later queued frame superseded, dropped before they left.
    pub coalesced: u64,
    pub carried: u64,
    pub carried_bytes: u64,
    pub verdicts: u64,
    /// docs/spec/sync/peers.yaml, Released: verdicts heard of a frame this end neither holds nor
    /// has waiting, dropped, and verdicts kept beside a waiting frame.
    pub unheld: u64,
    pub pending: u64,
    /// Bytes of the `Undecided` an end sends as a link's `hello` arrives.
    pub replayed: u64,
    /// Verdicts sent answering a far end's `Undecided`.
    pub answered: u64,
    /// Records a far end's `Undecided` named that this end looked up.
    pub answer_reads: u64,
    pub notes: u64,
    /// docs/spec/sync/peers.yaml, Tree
    pub notes_held: u64,
    /// Notes taken as newer than the one held of their link.
    pub heard: u64,
    pub refused: u64,
    /// docs/spec/sync/peers.yaml, Members: messages naming as their subject an author or key no
    /// directory row lists, dropped as they arrived.
    pub strangers: u64,
    pub pushed: u64,
    /// Frames of a device the account log removed, dropped as they arrived.
    pub exiled: u64,
    /// docs/spec/sync/peers.yaml, Signed: frames, notes and `rejected`s not signed by their
    /// author's directory key, each refusing its link, and turns at which two signed frames of
    /// one author differ, each refusing both.
    pub forged: u64,
    pub equivocated: u64,
    /// docs/spec/sync/reclaim.yaml, Peered: placed frames that open their author's later draw,
    /// each naming the writer its fresh writer succeeded.
    pub successions: u64,
    /// Records custody and the push walk looked at.
    pub custody_visits: u64,
    pub push_visits: u64,
    /// The records, pushes and kept entries an admission removed (Principle 7).
    pub admit_visits: u64,
    /// The standing records an answer looked at again (Principle 7).
    pub answer_visits: u64,
    /// The rows filed pending since the last ask that a link's open, or an author's leaving the
    /// link set, asked of the log.
    pub reask_visits: u64,
    /// docs/spec/sync/peers.yaml, Keyrings: the tips messages and key records sent, and their
    /// bytes.
    pub tips: u64,
    pub keys: u64,
    pub key_bytes: u64,
    /// The members and links the tree's walks visited (docs/spec/principles.yaml, Cost).
    pub tree_visits: u64,
    /// Waiting frames a release tested.
    pub release_visits: u64,
    /// Bytes of a link's stream moved inside its buffer.
    pub copied: u64,
}

/// What an own record stands on: a field it wrote whose log has yet to land, or the least other
/// member's row of its fields the store holds unanswered ([`Stands`]), and the least placed record
/// one of its held records rests on.
#[derive(Clone, Copy, Debug, Default)]
struct Stood {
    on: Option<Stands>,
    rest: Option<(u32, Turn)>,
}

/// A message bound: a frame or a carried record writes and takes no more than a Convex mutation
/// may (docs/spec/runtime/limits/), so a longer one is refused `limit`
/// (docs/spec/sync/peers.yaml, Bounded).
pub const BOUND: usize = value::Limits::BYTES_WRITTEN + value::Limits::FUNCTION_ARGUMENT_BYTES;

/// What precedes a frame that the far end is not known to hold, each other author's counter
/// (docs/spec/sync/peers.yaml, Link).
type Barrier = Vec<(u32, Turn)>;

/// An author's cell: `(author, table, row, field)`.
type Cell = (u32, String, String, String);

/// Frames queued for a link that does not take bytes yet, coalesced: a frame this end authored,
/// every cell of which a later queued frame it authored writes, and that inserts, deletes, needs
/// and holds nothing, is dropped. Only the end's own later frame supersedes it, with no other
/// author's frame queued between them and the same barrier: a frame the end authored follows
/// every frame it held, so nothing queued before the run is ordered after it, and an equal
/// barrier means no frame the far end lacks lies between the two, so the later one waits on
/// nothing the dropped one did not and a frame that follows the dropped one waits on all the
/// later one waits on (docs/spec/sync/peers.yaml, Link).
#[derive(Default)]
struct Queue {
    frames: Vec<Option<(Frame, Barrier)>>,
    live: Vec<usize>,
    cells: FxHashMap<Cell, usize>,
    /// The author of the last frame queued and where its run of frames begins.
    run: Option<(u32, usize)>,
}

/// The cells `frame` writes and whether the frame can be superseded.
fn cells(frame: &Frame) -> (Vec<Cell>, bool) {
    let mut out = Vec::new();
    let mut droppable = frame.inserts.is_empty()
        && frame.fields.is_empty()
        && frame.held.is_empty()
        && frame.needs.is_empty();
    for (at, image) in frame.images.iter().enumerate() {
        match image {
            Image::Value {
                table,
                row_id,
                value,
                ..
            } => {
                if let Some(object) = value.as_object() {
                    out.extend(object.entries().map(|(name, _)| {
                        (
                            frame.author,
                            table.clone(),
                            row_id.clone(),
                            name.to_string(),
                        )
                    }));
                }
                for unset in &frame.unset {
                    if usize::try_from(unset.image).ok() == Some(at) {
                        out.extend(unset.fields.iter().map(|name| {
                            (frame.author, table.clone(), row_id.clone(), name.clone())
                        }));
                    }
                }
            }
            Image::Deleted { .. } => droppable = false,
        }
    }
    (out, droppable)
}

const fn rank(frame: &Frame) -> (u64, u32, Turn) {
    (frame.stamp, frame.author, frame.turn())
}

impl Queue {
    fn push(&mut self, me: u32, frame: Frame, past: Barrier) -> u64 {
        let (written, _) = cells(&frame);
        let own = frame.author == me;
        let at = self.frames.len();
        let start = match self.run {
            Some((author, start)) if author == frame.author => start,
            _ => at,
        };
        self.run = Some((frame.author, start));
        let mut dropped = 0;
        for cell in &written {
            let Some(before) = self.cells.insert(cell.clone(), at) else {
                continue;
            };
            if before < start {
                continue;
            }
            let Some(live) = self.live.get_mut(before) else {
                continue;
            };
            *live = live.saturating_sub(1);
            if *live > 0 {
                continue;
            }
            let Some(slot) = self.frames.get_mut(before) else {
                continue;
            };
            if own
                && slot.as_ref().is_some_and(|(earlier, before)| {
                    cells(earlier).1 && rank(earlier) < rank(&frame) && *before == past
                })
            {
                *slot = None;
                dropped += 1;
            }
        }
        self.live.push(written.len());
        self.frames.push(Some((frame, past)));
        dropped
    }

    fn take(&mut self) -> Vec<(Frame, Barrier)> {
        self.cells.clear();
        self.live.clear();
        self.run = None;
        std::mem::take(&mut self.frames)
            .into_iter()
            .flatten()
            .collect()
    }
}

/// A record's rank and its `(author, counter)`.
type Ranked = ((u64, u32, Turn), (u32, Turn));

/// docs/spec/sync/peers.yaml, Link
#[derive(Clone, Copy, PartialEq, Eq)]
enum Greeted {
    Awaited,
    Held,
}

struct Link {
    peer: Key,
    greeted: Greeted,
    /// The authors the far end takes from this end (docs/spec/sync/peers.yaml, Link).
    takes: BTreeSet<u32>,
    /// The authors the far end left, each `left` owed it after the frames queued before it.
    owed: Vec<u32>,
    /// Frames that arrived and wait for their barrier, or for a frame before them on the link
    /// that precedes them, in arrival order.
    waiting: Waits,
    /// What the far end holds or dropped as superseded, an author's last counter.
    far: BTreeMap<u32, Turn>,
    /// The last counter of each author this end wrote to the stream.
    sent: BTreeMap<u32, Turn>,
    queue: Queue,
    writable: bool,
    inbound: Inbound,
    /// Records this end sent it to push.
    carried: BTreeSet<(u32, Turn)>,
    /// The far end takes records to push for this member while its lane is down, as it last told.
    carrier: bool,
}

impl Link {
    /// The whole messages the stream holds with `bytes` behind what it held, and the fault that
    /// ends the reading: a partial message stays where it lies, and a length past the bound faults
    /// as soon as it arrives ([`Inbound`]), its moves counted in `copied`.
    fn read(&mut self, bytes: &[u8], copied: &mut u64) -> (Vec<Message>, Option<Fault>) {
        self.inbound.extend(bytes);
        let mut messages = Vec::new();
        let mut fault = None;
        loop {
            let body = match self.inbound.next(BOUND) {
                Next::Whole(body) => body,
                Next::Partial => break,
                Next::Past => {
                    fault = Some(Fault::Oversize);
                    break;
                }
                Next::Garbled => {
                    fault = Some(Fault::Garbled);
                    break;
                }
            };
            let Ok(message) = Message::decode(body) else {
                fault = Some(Fault::Garbled);
                break;
            };
            // docs/spec/sync/peers.yaml, Bounded
            if message.stamp().is_some_and(|stamp| stamp > sequence::SAFE) {
                fault = Some(Fault::Oversize);
                break;
            }
            messages.push(message);
        }
        self.inbound.settle(copied);
        (messages, fault)
    }
}

/// One author's route as the tree chose it (docs/spec/sync/peers.yaml, Tree).
pub struct Route {
    pub author: u32,
    pub link: Option<u32>,
    pub leaving: bool,
    pub held: u64,
}

/// Where this end takes an author's frames from (docs/spec/sync/peers.yaml, Link).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Up {
    /// `take` went over the link: the author's frames come over it alone.
    Taken(u32),
    /// `leave` went over the link, its `left` not yet in: frames still in flight come over it.
    Left(u32),
}

impl Up {
    const fn link(self) -> u32 {
        match self {
            Self::Taken(link) | Self::Left(link) => link,
        }
    }
}

/// Frames waiting in arrival order, of which the first `scanned` were tested against what this
/// end held at `epoch` and kept, the least stamp among them `lowest`: a frame that arrives while
/// nothing placed is tested alone, since what the earlier ones wait on has not moved
/// (docs/spec/principles.yaml, Cost).
#[derive(Default)]
struct Waits {
    frames: Vec<Arrival>,
    scanned: usize,
    lowest: u64,
    epoch: u64,
}

/// A frame that arrived over a link and is not yet placed.
struct Arrival {
    frame: Frame,
    given: Option<Given>,
    signature: Signature,
    past: Barrier,
}

/// A record this member may push: its own, queued and not yet admitted, or another member's
/// it was handed, with the replica its author pushes it as.
struct Record {
    frame: Frame,
    push: Push,
    replica: Replica,
}

/// docs/spec/mutations/admission.yaml, Carried: a record with files, uploads or held fields
/// travels only with its author, whose device holds their calls and fence.
fn travels(push: &Push) -> bool {
    push.files.is_empty() && push.uploads == 0 && push.held.is_empty()
}

pub struct Links {
    me: u32,
    key: Key,
    /// docs/spec/sync/peers.yaml, Signed: the seed this end signs its frames with, and the
    /// directory's key of each author index, which every frame placed here is signed by.
    seed: seal::Seed,
    signers: BTreeMap<u32, Key>,
    lane: bool,
    ends: BTreeMap<u32, Link>,
    /// Every end's last note of each of its links.
    notes: BTreeMap<(Key, Key), Note>,
    /// The devices the account log removed (docs/spec/sync/peers.yaml, Members).
    removed: BTreeSet<Key>,
    /// Frames that waited on a link that closed, in arrival order: a `left` may have named them,
    /// so the next upstream of their author starts past them and they place from here.
    stranded: Waits,
    /// Moves on each change to what a waiting frame waits on: the frames this end holds, or the
    /// authors the account log removed.
    epoch: u64,
    /// The member each author index names, from the notes.
    authors: BTreeMap<u32, Key>,
    /// The authors whose frames the session holds: each is known, though no note has named it
    /// since this end began, so one no link reaches has left (docs/spec/sync/peers.yaml, Return).
    framed: BTreeSet<u32>,
    tree: BTreeSet<u32>,
    /// The link set and its spanning forest, kept as each note moves one link
    /// (docs/spec/sync/peers.yaml, Tree).
    forest: tree::Forest,
    /// The forest's version `hops` was walked at.
    walked: u64,
    /// Each member the forest's part holding this end reaches, with the neighbour its path leaves
    /// by, and this end's tree link to each such neighbour.
    hops: BTreeMap<Key, Key>,
    toward: BTreeMap<Key, u32>,
    /// Every author a note, a frame, an upstream or a link's vector named: the authors an upstream
    /// is chosen for, kept as each is named rather than gathered on each choice.
    known: BTreeSet<u32>,
    /// The link each author's frames come over, and the counter a `left` brought each author's
    /// frames through, which the next `take` starts past.
    upstreams: BTreeMap<u32, Up>,
    floors: BTreeMap<u32, Turn>,
    /// Each author's last counter the session holds, with that frame's stamp.
    held: BTreeMap<u32, (Turn, u64)>,
    /// The deployment's admission vector as this end heard it.
    admitted: BTreeMap<u32, Turn>,
    records: BTreeMap<(u32, Turn), Record>,
    /// This member's own records whose field rows stand on another member's row its store holds
    /// unanswered (docs/spec/sync/peers.yaml, Return).
    standing: BTreeSet<Turn>,
    /// Each standing record by the least other member's row it stands on, `(author, counter)`,
    /// and by the least placed record it rests on, with those keys by the record: an answer looks
    /// again only at the records standing on the rows the store answered, or resting on records
    /// an admission reached, so the answers a session takes cost the records they reach
    /// (docs/spec/principles.yaml, Cost).
    rows: BTreeSet<((u32, Turn), Turn)>,
    rests: BTreeSet<((u32, Turn), Turn)>,
    /// The standing records written before their field's log landed: each carries no row of it
    /// until the landing, which is judged from the least, since a record that waits holds back
    /// every later one of this member's (docs/spec/sync/peers.yaml, Return).
    landing: BTreeSet<Turn>,
    waiting: BTreeMap<Turn, Stood>,
    /// Whether an end or a removal may have dropped rows a standing record stands on outside
    /// any admission, so the next answer looks at every standing record once.
    restand: bool,
    /// This member's own records that stand or stood on such a row: each travels only with this
    /// member, which lowers it (docs/spec/sync/peers.yaml, Carried).
    solo: BTreeSet<Turn>,
    pushing: BTreeSet<(u32, Turn)>,
    /// This end's host pushes the records a member hands it (docs/spec/sync/peers.yaml, Carried).
    carrier: bool,
    /// This member's records a neighbour pushes for it, by counter, each with its link.
    handed: BTreeMap<Turn, u32>,
    /// The counter through which custody found each own record pushing or handed, where its next
    /// walk begins, so a record is walked once (Principle 7).
    custodied: Turn,
    /// Each author's first counter the push walk did not release, where its next walk begins.
    released: BTreeMap<u32, Turn>,
    /// The records a member handed this end by custody, each with the link it came over.
    kept: BTreeMap<(u32, Turn), u32>,
    /// Admissions this end heard since it last told its links, each author's greatest, and the
    /// link that told it, which hears none of them back: one message a link for every admission
    /// the effects since the last drain carry.
    told: BTreeMap<u32, (Turn, Option<u32>)>,
    /// The frames waiting at this end, by `(author, counter)`, each with the copies of it that
    /// wait, and a verdict on each of them, heard before it placed, with the link it came over:
    /// what verdicts make this end hold is bounded by the frames it holds
    /// (docs/spec/sync/peers.yaml, Released).
    arrived: BTreeMap<(u32, Turn), u32>,
    verdicts: BTreeMap<(u32, Turn), (Verdict, u32)>,
    /// The link each author's frames last came over: the tree's way toward it.
    via: BTreeMap<u32, u32>,
    /// docs/spec/sync/peers.yaml, Keyrings: the keyrings this end holds, as its host last told it.
    tips: Vec<Tip>,
    effects: Vec<Effect>,
    pub counts: Counts,
}

impl Links {
    /// The session's links as this end begins, its store's session open: none yet, each author
    /// whose frames the session holds known.
    pub fn open(
        store: &EmbeddedStore,
        me: u32,
        seed: seal::Seed,
        lane: bool,
    ) -> Result<Self, StorageError> {
        let key = seed.key();
        let vector = store.session().vector()?;
        let mut held = BTreeMap::new();
        for (author, counter) in &vector {
            if *author == me {
                continue;
            }
            let stamp = store
                .session()
                .frame(*author, *counter)?
                .map_or_default(|frame| frame.stamp);
            held.insert(*author, (*counter, stamp));
        }
        // docs/spec/sync/peers.yaml, Stamp: this end holds its own frames through the last that
        // holds its stamp; those waiting after it rank above every stamp, so a barrier never
        // walks them, and each joins `held` as its send stamps it.
        if let Some(sent) = store.session().sent()? {
            held.insert(me, sent);
        }
        Ok(Self {
            me,
            key,
            seed,
            signers: BTreeMap::from([(me, key)]),
            lane,
            ends: BTreeMap::new(),
            notes: BTreeMap::new(),
            removed: BTreeSet::new(),
            stranded: Waits::default(),
            epoch: 1,
            authors: BTreeMap::from([(me, key)]),
            framed: vector.iter().map(|(author, _)| *author).collect(),
            tree: BTreeSet::new(),
            forest: tree::Forest::default(),
            walked: 0,
            hops: BTreeMap::new(),
            toward: BTreeMap::new(),
            known: vector.iter().map(|(author, _)| *author).collect(),
            upstreams: BTreeMap::new(),
            floors: BTreeMap::new(),
            held,
            admitted: BTreeMap::new(),
            records: BTreeMap::new(),
            standing: BTreeSet::new(),
            rows: BTreeSet::new(),
            rests: BTreeSet::new(),
            landing: BTreeSet::new(),
            waiting: BTreeMap::new(),
            restand: false,
            solo: BTreeSet::new(),
            pushing: BTreeSet::new(),
            carrier: false,
            handed: BTreeMap::new(),
            custodied: Turn::default(),
            released: BTreeMap::new(),
            kept: BTreeMap::new(),
            told: BTreeMap::new(),
            arrived: BTreeMap::new(),
            verdicts: BTreeMap::new(),
            via: BTreeMap::new(),
            tips: Vec::new(),
            effects: Vec::new(),
            counts: Counts::default(),
        })
    }

    /// The effects since the last drain, the admissions heard since then told each link once,
    /// in one message.
    pub fn effects(&mut self) -> std::vec::Drain<'_, Effect> {
        if !self.told.is_empty() {
            let told = std::mem::take(&mut self.told);
            for link in self.opened_links() {
                let admitted: Vec<(u32, Turn)> = told
                    .iter()
                    .filter(|(_, (_, from))| *from != Some(link))
                    .map(|(author, (counter, _))| (*author, *counter))
                    .collect();
                if !admitted.is_empty() {
                    self.send(link, Message::Admitted(admitted).encode());
                }
            }
        }
        self.effects.drain(..)
    }

    /// The records this member holds to push, its own unadmitted among them.
    #[must_use]
    pub fn held(&self, author: u32, counter: Turn) -> Option<&Push> {
        self.records
            .get(&(author, counter))
            .map(|record| &record.push)
    }

    /// Another member's record this end released to push as carried, and the replica its
    /// author pushes it as (docs/spec/mutations/admission.yaml, Carried).
    #[must_use]
    pub fn carried_record(&self, author: u32, counter: Turn) -> Option<(&Push, Replica)> {
        self.records
            .get(&(author, counter))
            .map(|record| (&record.push, record.replica))
    }

    /// The turn `author`'s records are admitted through, as this end heard it.
    #[must_use]
    pub fn through(&self, author: u32) -> Turn {
        self.admitted.get(&author).copied().unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Carried: the deployment answered the carried record `counter`
    /// of `author` without admitting it (another identity, a clock or a counter it does not take
    /// next, or the call refused): this end holds it no more, and its author pushes it.
    pub fn returned(&mut self, author: u32, counter: Turn) {
        let key = (author, counter);
        if self.pushing.remove(&key) {
            self.records.remove(&key);
            self.kept.remove(&key);
            self.unrelease(author, counter);
        }
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment answered the carried record `counter`
    /// of `author` rejected, which goes to the session as its author's verdict would, this end's
    /// alone: no author signed it, so it is sent on by none.
    pub fn rejected(
        &mut self,
        store: &EmbeddedStore,
        author: u32,
        counter: Turn,
    ) -> Result<(), StorageError> {
        let verdict = Verdict {
            author,
            counter,
            rejected: true,
            inserts: Vec::new(),
            proof: None,
        };
        self.verdict(store, verdict, None)
    }

    /// docs/spec/sync/peers.yaml, Signed: takes back the frame held at `(author, counter)`, whose
    /// author signed `forked` at it too, and sends the verdict round once with it, however often
    /// it arrives.
    fn equivocated(
        &mut self,
        store: &EmbeddedStore,
        (author, counter): (u32, Turn),
        forked: (Frame, Signature),
    ) -> Result<(), StorageError> {
        if let Some(held) = store.session().frame(author, counter)?
            && matches!(store.session().verdict(&held)?, Some(Decided::Rejected(_)))
        {
            return Ok(());
        }
        self.counts.equivocated += 1;
        let verdict = Verdict {
            author,
            counter,
            rejected: true,
            inserts: Vec::new(),
            proof: Some(Proof::Forked(Box::new(forked))),
        };
        self.verdict(store, verdict, None)
    }

    /// docs/spec/sync/peers.yaml, Observed: each author named, with the link its frames come over
    /// and the counter of its last frame held.
    pub fn routes(&self) -> impl Iterator<Item = Route> + '_ {
        self.known.iter().map(|author| {
            let up = self.upstreams.get(author);
            Route {
                author: *author,
                link: up.map(|up| match *up {
                    Up::Taken(link) | Up::Left(link) => link,
                }),
                leaving: matches!(up, Some(Up::Left(_))),
                held: self
                    .held
                    .get(author)
                    .map_or_default(|(turn, _)| turn.counter),
            }
        })
    }

    /// The frames waiting at this end on a barrier (docs/spec/sync/peers.yaml, Released).
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.arrived.len()
    }

    /// The links in the tree, by their peers' keys.
    #[must_use]
    pub fn tree(&self) -> Vec<Key> {
        self.tree
            .iter()
            .filter_map(|link| self.ends.get(link).map(|link| link.peer))
            .collect()
    }
}

/// The verdict an end sends of what it decided of `author`'s record `counter`: none for a
/// rejection its author did not sign, which is this end's alone (docs/spec/sync/peers.yaml,
/// Released).
fn told(author: u32, counter: Turn, decided: Decided) -> Option<Verdict> {
    let (rejected, inserts, proof) = match decided {
        Decided::Rejected(vouch) => (true, Vec::new(), Some(Proof::Signed(vouch?))),
        Decided::Inserted(inserts) => (false, inserts, None),
    };
    Some(Verdict {
        author,
        counter,
        rejected,
        inserts,
        proof,
    })
}
