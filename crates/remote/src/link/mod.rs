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
pub mod key;
pub mod lease;
pub mod room;
pub mod senders;
mod tree;
pub mod wire;

use std::collections::{BTreeMap, BTreeSet};

use endpoint::peer::{Event, Fault, Hello};
use rustc_hash::FxHashMap;
use storage::push::{Frame, Image, Push};
use storage::{Decided, EmbeddedStore, Given, Prior, Signature, Stands, StorageError, Turn};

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
    Pending { held: Vec<storage::PlacedHeld> },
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

struct Link {
    peer: Key,
    /// The far end's `hello` arrived.
    hello: bool,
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
    /// The stream's bytes not yet read as whole messages: those from `read` on.
    buffer: Vec<u8>,
    read: usize,
    /// Records this end sent it to push.
    carried: BTreeSet<(u32, Turn)>,
    /// The far end takes records to push for this member while its lane is down, as it last told.
    carrier: bool,
}

impl Link {
    /// The whole messages the stream holds with `bytes` behind what it held, and the fault that
    /// ends the reading: a partial message stays where it lies, and the read prefix goes once it
    /// is at least half the buffer, so each byte moves at most once more than it arrived, its
    /// moves counted in `copied` (docs/spec/principles.yaml, Cost).
    fn read(&mut self, bytes: &[u8], copied: &mut u64) -> (Vec<Message>, Option<Fault>) {
        self.buffer.extend_from_slice(bytes);
        let mut at = self.read;
        let mut messages = Vec::new();
        let mut fault = None;
        while at < self.buffer.len() {
            let mut reader = value::Reader::new(self.buffer.get(at..).unwrap_or_default());
            let Ok(length) = reader.count() else {
                break;
            };
            if length > BOUND {
                fault = Some(Fault::Oversize);
                break;
            }
            let start = at + reader.at();
            let Some(body) = self.buffer.get(start..start + length) else {
                break;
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
            at = start + length;
        }
        if at == self.buffer.len() {
            self.buffer.clear();
            at = 0;
        } else if at * 2 >= self.buffer.len() {
            *copied += (self.buffer.len() - at) as u64;
            self.buffer.drain(..at);
            at = 0;
        }
        self.read = at;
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
    Taking(u32),
    /// `leave` went over the link, its `left` not yet in: frames still in flight come over it.
    Leaving(u32),
}

impl Up {
    const fn link(self) -> u32 {
        match self {
            Self::Taking(link) | Self::Leaving(link) => link,
        }
    }
}

/// Frames waiting in arrival order, of which the first `scanned` were tested against what this
/// end held at `epoch` and kept, the least stamp among them `lowest`: a frame that arrives while
/// nothing placed is tested alone, since what the earlier ones wait on has not moved
/// (docs/spec/principles.yaml, Cost).
#[derive(Default)]
struct Waits {
    frames: Vec<Waiting>,
    scanned: usize,
    lowest: u64,
    epoch: u64,
}

/// A frame that arrived over a link and is not yet placed.
struct Waiting {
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
                    Up::Taking(link) | Up::Leaving(link) => link,
                }),
                leaving: matches!(up, Some(Up::Leaving(_))),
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

    /// docs/spec/sync/peers.yaml, Members: a link to the member `peer` opened, its key proven, and
    /// the session took it (`endpoint::peer`, `Admit::Member`).
    pub fn opened(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        peer: Key,
    ) -> Result<(), StorageError> {
        self.ends.insert(
            link,
            Link {
                peer,
                hello: false,
                takes: BTreeSet::new(),
                owed: Vec::new(),
                waiting: Waits::default(),
                far: BTreeMap::new(),
                sent: BTreeMap::new(),
                queue: Queue::default(),
                writable: true,
                buffer: Vec::new(),
                read: 0,
                carried: BTreeSet::new(),
                carrier: false,
            },
        );
        let hello = Message::Hello {
            vector: Self::vector(store)?,
            tips: self.tips.clone(),
        };
        self.counts.hellos += 1;
        let bytes = hello.encode();
        self.counts.hello_bytes += bytes.len() as u64;
        self.send(link, bytes);
        if self.takes() {
            self.send(link, Message::Lane(true).encode());
        }
        let held: Vec<Vec<u8>> = self
            .notes
            .values()
            .map(|note| Message::Note(note.clone()).encode())
            .collect();
        for bytes in held {
            self.counts.notes += 1;
            self.send(link, bytes);
        }
        self.note(store, peer, true)?;
        if !self.admitted.is_empty() {
            let admitted = self.admitted.iter().map(|(a, c)| (*a, *c)).collect();
            self.send(link, Message::Admitted(admitted).encode());
        }
        self.retree(store)
    }

    /// docs/spec/sync/peers.yaml, Members: the account log removed the device `key`. Its links
    /// close `identity`, no note naming it holds, so it leaves every tree, and no frame or record
    /// of its author is taken or sent on from then; a barrier that names one of its frames waits
    /// on nothing.
    pub fn removed(&mut self, store: &EmbeddedStore, key: Key) -> Result<(), StorageError> {
        if !self.removed.insert(key) {
            return Ok(());
        }
        self.restand = true;
        let links: Vec<u32> = self
            .ends
            .iter()
            .filter(|(_, open)| open.peer == key)
            .map(|(link, _)| *link)
            .collect();
        self.notes
            .retain(|(from, to), _| *from != key && *to != key);
        for near in self.forest.near(&key) {
            self.forest.remove(&key, &near);
        }
        self.counts.tree_visits = self.forest.visits();
        let gone: BTreeSet<u32> = self
            .signers
            .iter()
            .chain(&self.authors)
            .filter(|(_, of)| **of == key)
            .map(|(author, _)| *author)
            .collect();
        for open in self.ends.values_mut() {
            open.waiting
                .frames
                .retain(|waiting| !gone.contains(&waiting.frame.author));
            open.takes.retain(|author| !gone.contains(author));
        }
        self.stranded
            .frames
            .retain(|waiting| !gone.contains(&waiting.frame.author));
        self.arrived.retain(|(author, _), _| !gone.contains(author));
        self.verdicts
            .retain(|(author, _), _| !gone.contains(author));
        self.epoch += 1;
        self.records.retain(|(author, _), _| !gone.contains(author));
        self.pushing.retain(|(author, _)| !gone.contains(author));
        self.released.retain(|author, _| !gone.contains(author));
        for link in links {
            self.part(store, link, Event::Removed)?;
        }
        let mut leaves: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for author in &gone {
            if let Some(Up::Taking(link)) = self.upstreams.get(author).copied() {
                leaves.entry(link).or_default().push(*author);
                self.upstreams.insert(*author, Up::Leaving(link));
            }
        }
        for (link, authors) in leaves {
            self.send(link, Message::Leave(authors).encode());
        }
        self.retree(store)
    }

    /// docs/spec/sync/peers.yaml, Signed: whether `signature` is, over the frame's bytes, the
    /// key the directory gives the frame's author.
    fn signed(&self, frame: &Frame, signature: &Signature) -> bool {
        let Some(key) = self.signers.get(&frame.author) else {
            return false;
        };
        let mut bytes = value::Writer::new();
        frame.encode(&mut bytes);
        seal::framed_by(key, &bytes.finish(), signature)
    }

    /// Whether the account log removed the device `author` names.
    fn exiled(&self, author: u32) -> bool {
        [self.signers.get(&author), self.authors.get(&author)]
            .into_iter()
            .flatten()
            .any(|key| self.removed.contains(key))
    }

    /// A link ended, by either end or the transport.
    pub fn ended(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(gone) = self.ends.remove(&link) else {
            return Ok(());
        };
        self.restand = true;
        self.stranded.frames.extend(gone.waiting.frames);
        self.upstreams.retain(|_, up| up.link() != link);
        self.note(store, gone.peer, false)?;
        self.unhand(store, link)?;
        self.unkeep(Some(link));
        self.retree(store)?;
        self.custody(store)?;
        self.push();
        Ok(())
    }

    /// A link takes bytes again.
    pub fn writable(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        if let Some(open) = self.ends.get_mut(&link) {
            open.writable = true;
        }
        self.flush(store, link)
    }

    /// The lane to the deployment rose or fell: down, this end takes no record to push, and
    /// those handed it it has not pushed go back to their authors.
    pub fn lane(&mut self, store: &EmbeddedStore, up: bool) -> Result<(), StorageError> {
        let took = self.takes();
        self.lane = up;
        if !up {
            self.unkeep(None);
        }
        self.lanes(took);
        self.custody(store)?;
        self.push();
        Ok(())
    }

    /// This end's host pushes the records a member hands it (docs/spec/sync/peers.yaml,
    /// Carried): its links hear it takes them while its lane is up.
    pub fn carries(&mut self) {
        let took = self.takes();
        self.carrier = true;
        self.lanes(took);
    }

    const fn takes(&self) -> bool {
        self.lane && self.carrier
    }

    /// Tells every link whether this end takes records to push, when that moved from `took`.
    fn lanes(&mut self, took: bool) {
        let takes = self.takes();
        if takes == took {
            return;
        }
        let bytes = Message::Lane(takes).encode();
        for link in self.opened_links() {
            self.send(link, bytes.clone());
        }
    }

    /// Drops the records handed this end by custody, over `from` or every link, that it has not
    /// released to push: their author takes them back on the same event.
    fn unkeep(&mut self, from: Option<u32>) {
        let kept = std::mem::take(&mut self.kept);
        for (key, link) in kept {
            if from.is_some_and(|from| from != link) {
                self.kept.insert(key, link);
            } else if !self.pushing.contains(&key) {
                self.records.remove(&key);
            }
        }
    }

    /// This member queued its record `counter`, `push` as its outbox holds it: its frame goes to
    /// every tree link that lacks it once it holds its stamp (Stamp). Answers false while the
    /// frame waits on its gate, unsent, so the record is offered again.
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        counter: Turn,
        push: Push,
    ) -> Result<bool, StorageError> {
        if !store.session().stamped(counter, false)? {
            return Ok(false);
        }
        // docs/spec/storage/durability.md, Marker
        store.replica().arm()?;
        let seed = &self.seed;
        let Some(frame) = store
            .session()
            .send(counter, &mut |bytes| seed.framed(bytes))?
        else {
            return Ok(true);
        };
        let replica = Replica {
            id: store.replica().id()?,
            root: store.replica().root()?,
        };
        let held = self.held.entry(self.me).or_default();
        if frame.turn() >= held.0 {
            *held = (frame.turn(), frame.stamp);
            self.epoch += 1;
        }
        self.forward(store, &frame, None)?;
        let on = store.fields().stands(&push)?;
        if on.is_some() {
            self.solo.insert(counter);
        }
        let rest = store.fields().held_resting(&push.held)?;
        self.stand(counter, Stood { on, rest });
        if !travels(&push) || push.fields.iter().any(|field| field.expected.is_some()) {
            self.solo.insert(counter);
        }
        self.records.insert(
            (self.me, counter),
            Record {
                frame,
                push,
                replica,
            },
        );
        self.custody(store)?;
        self.push();
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Return: the store answered rows of other members, or landed
    /// the field an own record was written before, so each own record that stood on one may go,
    /// or stands on the rows its landing made.
    pub fn answered(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let answers = store.fields().answers()?;
        let landed = self.landed(store)?;
        let due: BTreeSet<Turn> = if std::mem::take(&mut self.restand) {
            self.standing.clone()
        } else {
            let mut due = BTreeSet::new();
            for on in answers {
                due.extend(
                    self.rows
                        .range((on, Turn::default())..=(on, Turn::MAX))
                        .map(|(_, counter)| *counter),
                );
            }
            for (author, through) in &self.admitted {
                due.extend(
                    self.rests
                        .range(
                            ((*author, Turn::default()), Turn::default())
                                ..=((*author, *through), Turn::MAX),
                        )
                        .map(|(_, counter)| *counter),
                );
            }
            due.extend(landed);
            due
        };
        let mut freed = false;
        for counter in due {
            self.counts.answer_visits += 1;
            let on = match self.records.get(&(self.me, counter)) {
                Some(record) => Stood {
                    on: store.fields().stands(&record.push)?,
                    rest: store.fields().held_resting(&record.push.held)?,
                },
                None => Stood::default(),
            };
            self.unstand(counter);
            freed |= on.on.is_none() && on.rest.is_none();
            self.stand(counter, on);
        }
        if freed {
            self.push();
        }
        Ok(())
    }

    /// The own records standing on their field's landing whose field landed, or was let go,
    /// from the least on, each holding the push its landing rewrote (docs/spec/fields/log.yaml,
    /// Unlanded): a landing is looked at only for the least such record, which holds back every
    /// later one, so an input costs one look while it waits (docs/spec/principles.yaml, Cost).
    fn landed(&mut self, store: &EmbeddedStore) -> Result<Vec<Turn>, StorageError> {
        let mut landed = Vec::new();
        while let Some(&counter) = self.landing.first() {
            self.counts.answer_visits += 1;
            let Some(record) = self.records.get_mut(&(self.me, counter)) else {
                self.unstand(counter);
                self.landing.remove(&counter);
                continue;
            };
            if store.fields().landing(&record.push)? {
                break;
            }
            if let Some(push) = store.remote().envelope().push(&record.push.mutation_id)? {
                record.push = push;
            }
            self.landing.remove(&counter);
            landed.push(counter);
        }
        Ok(landed)
    }

    /// Own record `counter` stands on what `stood` names, or on nothing.
    fn stand(&mut self, counter: Turn, stood: Stood) {
        if stood.on.is_none() && stood.rest.is_none() {
            return;
        }
        self.standing.insert(counter);
        match stood.on {
            Some(Stands::Row(author, turn)) => {
                self.rows.insert(((author, turn), counter));
            }
            Some(Stands::Landing) => {
                self.landing.insert(counter);
            }
            None => {}
        }
        if let Some(rest) = stood.rest {
            self.rests.insert((rest, counter));
        }
        self.waiting.insert(counter, stood);
    }

    /// Own record `counter` stands on nothing.
    fn unstand(&mut self, counter: Turn) {
        self.standing.remove(&counter);
        self.unwait(counter);
    }

    fn unwait(&mut self, counter: Turn) {
        let Some(stood) = self.waiting.remove(&counter) else {
            return;
        };
        match stood.on {
            Some(Stands::Row(author, turn)) => {
                self.rows.remove(&((author, turn), counter));
            }
            Some(Stands::Landing) => {
                self.landing.remove(&counter);
            }
            None => {}
        }
        if let Some(rest) = stood.rest {
            self.rests.remove(&(rest, counter));
        }
    }

    /// docs/spec/sync/peers.yaml, Signed: the directory's key of each author index, this end's
    /// own included, as the directory last answered them.
    pub fn listed(&mut self, signers: BTreeMap<u32, Key>) {
        self.signers = signers;
        self.signers.insert(self.me, self.key);
    }

    /// The deployment admitted `author`'s records through `counter`.
    pub fn admitted(&mut self, author: u32, counter: Turn) {
        if !self.admit(author, counter) {
            return;
        }
        self.announce(author, counter, None);
        self.push();
    }

    /// Notes the admission of `author`'s records through `counter` for every link but `from`.
    fn announce(&mut self, author: u32, counter: Turn, from: Option<u32>) {
        let told = self.told.entry(author).or_insert((counter, from));
        if told.0 < counter {
            *told = (counter, from);
        } else if told.0 == counter && told.1 != from {
            told.1 = None;
        }
    }

    /// The deployment decided this member's record `counter`: its verdict goes to the session.
    pub fn settled(
        &mut self,
        store: &EmbeddedStore,
        counter: Turn,
        rejected: bool,
        inserts: Vec<(String, String, String)>,
    ) -> Result<(), StorageError> {
        let proof =
            rejected.then(|| Proof::Signed(self.seed.said(&Verdict::statement(self.me, counter))));
        let verdict = Verdict {
            author: self.me,
            counter,
            rejected,
            inserts,
            proof,
        };
        self.verdict(store, verdict, None)?;
        self.admitted(self.me, counter);
        Ok(())
    }

    /// Bytes of a link's stream arrived.
    pub fn received(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        let (messages, mut fault) = open.read(bytes, &mut self.counts.copied);
        let mut arrived = false;
        for message in messages {
            // docs/spec/sync/peers.yaml, Bounded
            let Some(message) = message.listed(&self.signers) else {
                self.counts.strangers += 1;
                continue;
            };
            match message {
                Message::Frame { frame, .. } if self.exiled(frame.author) => {
                    self.counts.exiled += 1;
                }
                Message::Frame {
                    signature, frame, ..
                } if !self.signed(&frame, &signature) => {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Note(ref note)
                    if !seal::said_by(&note.from, &note.statement(), &note.signature) =>
                {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Verdict(ref verdict) if !self.vouched(verdict) => {
                    self.counts.forged += 1;
                    fault = Some(Fault::Forged);
                    break;
                }
                Message::Frame {
                    prior,
                    signature,
                    frame,
                    past,
                } => {
                    let given = prior.map(|prior| Given {
                        author: frame.author,
                        turn: frame.turn(),
                        prior,
                    });
                    if self
                        .upstreams
                        .get(&frame.author)
                        .is_none_or(|up| up.link() != link)
                    {
                        self.counts.off_tree += 1;
                    }
                    if let Some(open) = self.ends.get_mut(&link) {
                        *self
                            .arrived
                            .entry((frame.author, frame.turn()))
                            .or_default() += 1;
                        open.waiting.frames.push(Waiting {
                            frame,
                            given,
                            signature,
                            past,
                        });
                        arrived = true;
                    }
                }
                other => {
                    if std::mem::take(&mut arrived) {
                        self.release(store)?;
                    }
                    self.message(store, link, other)?;
                    if !self.ends.contains_key(&link) {
                        break;
                    }
                }
            }
        }
        if arrived {
            self.release(store)?;
        }
        if let Some(fault) = fault
            && self.ends.contains_key(&link)
        {
            self.part(store, link, Event::Fault(fault))?;
        }
        self.flush_all(store)
    }

    fn message(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        message: Message,
    ) -> Result<(), StorageError> {
        match message {
            Message::Hello { vector, tips } => {
                if !tips.is_empty() {
                    self.effects.push(Effect::Tips {
                        link,
                        tips,
                        reply: false,
                    });
                }
                self.hello(store, link, &vector)
            }
            Message::Take(take) => self.take(store, link, &take),
            Message::Leave(authors) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    for author in authors {
                        open.takes.remove(&author);
                        open.owed.push(author);
                    }
                }
                self.flush(store, link)
            }
            Message::Left(left) => {
                for (author, through) in left {
                    if self.upstreams.get(&author) == Some(&Up::Leaving(link)) {
                        self.upstreams.remove(&author);
                        let floor = self.floors.entry(author).or_default();
                        *floor = (*floor).max(through);
                    }
                }
                self.rechoose();
                Ok(())
            }
            Message::Holds(holds) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    for (author, counter) in holds {
                        self.known.insert(author);
                        let far = open.far.entry(author).or_default();
                        *far = (*far).max(counter);
                    }
                }
                self.rechoose();
                Ok(())
            }
            Message::Frame { .. } => Ok(()),
            Message::Verdict(verdict) => self.verdict(store, verdict, Some(link)),
            Message::Undecided(records) => self.undecided(store, link, records),
            Message::Note(note) => {
                if self.heard(note.clone()) {
                    let bytes = Message::Note(note).encode();
                    for other in self.opened_links() {
                        if other != link {
                            self.counts.notes += 1;
                            self.send(other, bytes.clone());
                        }
                    }
                    self.retree(store)?;
                }
                Ok(())
            }
            Message::Carried {
                to,
                replica,
                frame,
                push,
            } => {
                self.carried(link, to, replica, frame, *push);
                Ok(())
            }
            Message::Lane(takes) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    open.carrier = takes;
                }
                if !takes {
                    self.unhand(store, link)?;
                }
                self.custody(store)?;
                self.push();
                Ok(())
            }
            Message::Tips { tips, reply } => {
                self.effects.push(Effect::Tips { link, tips, reply });
                Ok(())
            }
            Message::Keys(records) => {
                self.effects.push(Effect::Keys { link, records });
                Ok(())
            }
            Message::Admitted(admitted) => {
                for (author, counter) in admitted {
                    if self.admit(author, counter) {
                        self.announce(author, counter, Some(link));
                    }
                }
                self.push();
                Ok(())
            }
        }
    }

    fn hello(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        vector: &[Entry],
    ) -> Result<(), StorageError> {
        if !self.holds(store, link, vector)? {
            return Ok(());
        }
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        open.hello = true;
        self.effects.push(Effect::Link {
            link,
            event: Event::Hello(Hello::Held),
        });
        let mut undecided = store.session().undecided()?;
        undecided
            .retain(|(author, counter)| open.far.get(author).is_some_and(|far| counter <= far));
        let replay: Vec<Vec<u8>> = undecided
            .chunks(value::Limits::ARRAY_ITEMS)
            .map(|page| Message::Undecided(page.to_vec()).encode())
            .collect();
        for bytes in replay {
            self.counts.replayed += bytes.len() as u64;
            self.send(link, bytes);
        }
        self.counts.reask_visits += store.fields().reask()? as u64;
        self.custody(store)?;
        self.push();
        self.rechoose();
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Chain: compares the far end's chains with this end's, refusing
    /// the link `identity` on a difference, and takes its vector as what it holds; answers
    /// whether the link stands.
    fn holds(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        vector: &[Entry],
    ) -> Result<bool, StorageError> {
        for entry in vector {
            let Some(theirs) = entry.chain else {
                continue;
            };
            if let Some(mine) = store.session().chain(entry.author, entry.turn)?
                && mine != theirs
            {
                self.part(store, link, Event::Hello(Hello::Forked))?;
                return Ok(false);
            }
        }
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(false);
        };
        for entry in vector {
            self.known.insert(entry.author);
            let far = open.far.entry(entry.author).or_default();
            *far = (*far).max(entry.turn);
            let sent = open.sent.entry(entry.author).or_default();
            *sent = (*sent).max(entry.turn);
        }
        Ok(true)
    }

    /// Places every waiting frame that may be placed, each link's in one commit and those a
    /// closed link stranded in another, until none may.
    fn release(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        loop {
            let mut moved = false;
            for link in self.opened_links() {
                let Some(open) = self.ends.get_mut(&link) else {
                    continue;
                };
                let mut waits = std::mem::take(&mut open.waiting);
                let ready = self.ready(&mut waits);
                if let Some(open) = self.ends.get_mut(&link) {
                    open.waiting = waits;
                }
                if !ready.is_empty() {
                    moved = true;
                    self.place(store, Some(link), ready)?;
                }
            }
            let mut waits = std::mem::take(&mut self.stranded);
            let ready = self.ready(&mut waits);
            self.stranded = waits;
            if !ready.is_empty() {
                moved = true;
                self.place(store, None, ready)?;
            }
            if !moved {
                return Ok(());
            }
        }
    }

    /// Takes from frames that arrived in order those that may be placed, the rest kept waiting: a
    /// frame waits until this end holds its barrier and every frame before it with a lesser
    /// stamp, so each wait is on a frame of a lesser stamp and none is circular.
    fn ready(&mut self, waits: &mut Waits) -> Vec<Waiting> {
        if waits.epoch != self.epoch {
            *waits = Waits {
                frames: std::mem::take(&mut waits.frames),
                scanned: 0,
                lowest: u64::MAX,
                epoch: self.epoch,
            };
        }
        let mut ready = Vec::new();
        if waits.scanned == waits.frames.len() {
            return ready;
        }
        let arrived = waits.frames.split_off(waits.scanned);
        for waiting in arrived {
            self.counts.release_visits += 1;
            let stamp = waiting.frame.stamp;
            let holds = waiting.past.iter().all(|(author, counter)| {
                self.held
                    .get(author)
                    .is_some_and(|(through, _)| through >= counter)
                    || self.exiled(*author)
            });
            if holds && stamp < waits.lowest {
                ready.push(waiting);
            } else {
                waits.lowest = waits.lowest.min(stamp);
                waits.frames.push(waiting);
            }
        }
        waits.scanned = waits.frames.len();
        ready
    }

    /// Places the frames `ready` in one commit, refusing the link on a fork, and sends each on
    /// to the links whose far ends take its author from this end.
    fn place(
        &mut self,
        store: &EmbeddedStore,
        link: Option<u32>,
        ready: Vec<Waiting>,
    ) -> Result<(), StorageError> {
        let given: Vec<Given> = ready.iter().filter_map(|waiting| waiting.given).collect();
        let signatures: Vec<Signature> = ready.iter().map(|waiting| waiting.signature).collect();
        let taken: Vec<Frame> = ready.into_iter().map(|waiting| waiting.frame).collect();
        let placed = store.session().place(&taken, &given, &signatures)?;
        self.epoch += 1;
        self.counts.duplicates += placed.skipped as u64;
        for frame in &taken {
            let key = (frame.author, frame.turn());
            if let Some(copies) = self.arrived.get_mut(&key) {
                *copies = copies.saturating_sub(1);
                if *copies == 0 {
                    self.arrived.remove(&key);
                }
            }
        }
        for (author, counter) in &placed.forked {
            let held = store.session().frame(*author, *counter)?;
            let forked = taken
                .iter()
                .zip(&signatures)
                .find(|(frame, _)| {
                    (frame.author, frame.turn()) == (*author, *counter)
                        && held.as_ref() != Some(*frame)
                })
                .map(|(frame, signature)| (frame.clone(), *signature));
            if let Some(forked) = forked {
                self.equivocated(store, (*author, *counter), forked)?;
            }
        }
        let mut rows = Vec::new();
        let mut known = false;
        let mut rose = BTreeMap::new();
        for frame in &taken {
            if frame.draw > 0 && frame.turn().before().is_none() && frame.succeeds.is_some() {
                self.counts.successions += 1;
            }
            if let Some(link) = link {
                if let Some(open) = self.ends.get_mut(&link) {
                    let far = open.far.entry(frame.author).or_default();
                    *far = (*far).max(frame.turn());
                    let sent = open.sent.entry(frame.author).or_default();
                    *sent = (*sent).max(frame.turn());
                }
                self.via.insert(frame.author, link);
            }
            known |= self.framed.insert(frame.author);
            self.known.insert(frame.author);
            let held = self.held.entry(frame.author).or_default();
            if frame.turn() > held.0 {
                *held = (frame.turn(), frame.stamp);
                if self
                    .authors
                    .get(&frame.author)
                    .is_none_or(|key| !self.reaches(key))
                {
                    rose.insert(frame.author, frame.turn());
                }
            }
            for image in &frame.images {
                let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
                rows.push((table.clone(), row_id.clone()));
            }
            self.forward(store, frame, link)?;
            if let Some(toward) = link.or_else(|| self.via.get(&frame.author).copied()) {
                self.need(toward, frame);
            }
        }
        if placed.commit.is_none() {
            rows.clear();
        }
        if !placed.held.is_empty() {
            self.effects.push(Effect::Pending { held: placed.held });
        }
        rows.extend(placed.rendered);
        if !rows.is_empty() {
            rows.sort_unstable();
            rows.dedup();
            self.effects.push(Effect::Held { rows });
        }
        let heard: Vec<(Verdict, u32)> = taken
            .iter()
            .filter_map(|frame| self.verdicts.remove(&(frame.author, frame.turn())))
            .collect();
        for (verdict, from) in heard {
            self.verdict(store, verdict, Some(from))?;
        }
        if !rose.is_empty() {
            self.counts.reask_visits += store.fields().reask()? as u64;
            let bytes = Message::Holds(rose.into_iter().collect()).encode();
            for other in self.tree.clone() {
                if Some(other) != link {
                    self.send(other, bytes.clone());
                }
            }
        }
        if known {
            self.push();
        }
        Ok(())
    }

    /// Takes a verdict on a frame this member holds: a rejected record's cells go back, interim,
    /// its author's signature kept beside the frame; the hosted ids it names of the rows it
    /// inserted are asked of the deployment, whose answer alone files them
    /// (docs/spec/sync/pages.yaml, Echo).
    fn decide(&mut self, store: &EmbeddedStore, verdict: &Verdict) -> Result<(), StorageError> {
        let (commit, rows) = if verdict.rejected {
            let rows = store
                .session()
                .frame(verdict.author, verdict.counter)?
                .map_or_else(Vec::new, |frame| {
                    frame
                        .images
                        .iter()
                        .map(|image| {
                            let (Image::Value { table, row_id, .. }
                            | Image::Deleted { table, row_id }) = image;
                            (table.clone(), row_id.clone())
                        })
                        .collect::<Vec<_>>()
                });
            let vouch = match &verdict.proof {
                Some(Proof::Signed(vouch)) => Some(vouch),
                Some(Proof::Forked(_)) | None => None,
            };
            let commit = store
                .session()
                .retract(verdict.author, verdict.counter, vouch)?;
            (commit, rows)
        } else {
            let named: Vec<(String, String)> = verdict
                .inserts
                .iter()
                .map(|(table, minted, _)| (table.clone(), minted.clone()))
                .collect();
            let inserts = store.session().unfiled(&named)?;
            if !inserts.is_empty() {
                self.effects.push(Effect::Resolve { inserts });
            }
            return Ok(());
        };
        if commit.is_some() {
            let mut rows = rows;
            rows.sort_unstable();
            rows.dedup();
            self.effects.push(Effect::Held { rows });
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Carried (need): `frame` names an insert this member holds the
    /// record of, unadmitted: the record goes back toward the frame's author.
    fn need(&mut self, link: u32, frame: &Frame) {
        for need in &frame.needs {
            if self
                .admitted
                .get(&need.author)
                .is_some_and(|through| *through >= Turn::new(need.draw, need.counter))
            {
                continue;
            }
            self.carry(
                link,
                (need.author, Turn::new(need.draw, need.counter)),
                Some(frame.author),
            );
        }
    }

    /// Sends the record `key` over `link`, once.
    fn carry(&mut self, link: u32, key: (u32, Turn), to: Option<u32>) {
        if key.0 == self.me && self.solo.contains(&key.1) {
            return;
        }
        let Some(record) = self.records.get(&key) else {
            return;
        };
        let Some(open) = self.ends.get_mut(&link) else {
            return;
        };
        if self.authors.get(&key.0) == Some(&open.peer) || !open.carried.insert(key) {
            return;
        }
        let bytes = Message::Carried {
            to,
            replica: record.replica,
            frame: record.frame.clone(),
            push: Box::new(record.push.clone()),
        }
        .encode();
        self.counts.carried += 1;
        self.counts.carried_bytes += bytes.len() as u64;
        self.send(link, bytes);
    }

    /// A record to push reached this end: it is held, never placed, since its frame reaches
    /// the end by the stream in its causal place (docs/spec/sync/peers.yaml, Carried).
    fn carried(&mut self, link: u32, to: Option<u32>, replica: Replica, frame: Frame, push: Push) {
        let key = (frame.author, frame.turn());
        if let Some(open) = self.ends.get_mut(&link) {
            open.carried.insert(key);
        }
        if self.exiled(key.0)
            || self
                .admitted
                .get(&key.0)
                .is_some_and(|through| *through >= key.1)
        {
            return;
        }
        self.records.entry(key).or_insert(Record {
            frame,
            push,
            replica,
        });
        match to {
            Some(to) => {
                if to != self.me
                    && let Some(&toward) = self.via.get(&to)
                    && toward != link
                {
                    self.carry(toward, key, Some(to));
                }
            }
            None => {
                self.kept.insert(key, link);
            }
        }
        self.push();
    }

    /// docs/spec/sync/peers.yaml, Carried (custody): with this member's lane down, each of its
    /// records it has not released to push, in counter order up to the first that travels only
    /// with its author, goes to one linked neighbour that takes records, the one it already
    /// hands them to or else the least key, which pushes them in its run; its
    /// own lane's rise hands no more, and a record handed comes back when the neighbour's link
    /// ends or it takes no more.
    fn custody(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.lane {
            return Ok(());
        }
        let taking = |open: &Link| open.hello && open.carrier;
        let Some(carrier) = self
            .handed
            .values()
            .copied()
            .find(|link| self.ends.get(link).is_some_and(taking))
            .or_else(|| {
                self.ends
                    .iter()
                    .filter(|(_, open)| taking(open))
                    .min_by_key(|(_, open)| open.peer)
                    .map(|(link, _)| *link)
            })
        else {
            return Ok(());
        };
        let mut handing = Vec::new();
        for (key, _) in self.records.range((
            std::ops::Bound::Excluded((self.me, self.custodied)),
            std::ops::Bound::Included((self.me, Turn::MAX)),
        )) {
            self.counts.custody_visits += 1;
            if self.solo.contains(&key.1) {
                break;
            }
            if !self.pushing.contains(key) && !self.handed.contains_key(&key.1) {
                handing.push(*key);
            }
            self.custodied = key.1;
        }
        if !handing.is_empty() {
            store
                .session()
                .custody(&handing.iter().map(|key| key.1).collect::<Vec<_>>(), &[])?;
        }
        for key in handing {
            self.handed.insert(key.1, carrier);
            self.carry(carrier, key, None);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: a link's `Undecided`, answered for what the far end's
    /// `hello` vector shows it holds, one page at most.
    fn undecided(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        mut records: Vec<(u32, Turn)>,
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get(&link) else {
            return Ok(());
        };
        records.retain(|(author, counter)| open.far.get(author).is_some_and(|far| counter <= far));
        records.sort_unstable();
        records.dedup();
        records.truncate(value::Limits::ARRAY_ITEMS);
        for (author, counter) in records {
            self.counts.answer_reads += 1;
            let Some(frame) = store.session().frame(author, counter)? else {
                continue;
            };
            let Some(verdict) = store
                .session()
                .verdict(&frame)?
                .and_then(|decided| told(author, counter, decided))
            else {
                continue;
            };
            let bytes = Message::Verdict(verdict).encode();
            self.counts.answered += 1;
            self.send(link, bytes);
        }
        Ok(())
    }

    /// The records handed over `link` come back: custody walks them again.
    fn unhand(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let mut back = Vec::new();
        self.handed.retain(|counter, to| {
            let kept = *to != link;
            if !kept {
                back.push(*counter);
            }
            kept
        });
        if back.is_empty() {
            return Ok(());
        }
        self.custodied = Turn::default();
        store.session().custody(&[], &back)
    }

    /// `author`'s record `counter` is no longer released: the push walk starts at it again.
    fn unrelease(&mut self, author: u32, counter: Turn) {
        if let Some(after) = self.released.get_mut(&author) {
            *after = (*after).min(Turn::new(counter.draw, counter.counter.saturating_sub(1)));
        }
    }

    /// docs/spec/sync/peers.yaml, Return: with the lane up, each record this member holds that
    /// the deployment lacks is pushed in stamp order, once its insert dependencies are admitted,
    /// or their authors left the link set with no record of them here, and an own record once no
    /// field row it stands on is unanswered here; an author is known by a
    /// note or by its frames the session holds, and every member the link set reaches is named
    /// by its own note, so a known author no note maps into the set has left; one neither names
    /// has not, so its dependants wait for the note; another author's record a need carried here
    /// is pushed only once that author left, which else pushes it itself. An author's records go as one run in
    /// counter order from the one after the last the deployment admitted, as one batch is
    /// admitted in order: a record that waits holds back every later one of its author, as one
    /// a neighbour pushes for this member does, and a custodian holding a later one than the
    /// run reaches waits for the one before it.
    fn push(&mut self) {
        if !self.lane {
            return;
        }
        let mut released: Vec<Ranked> = Vec::new();
        let mut from = (0, Turn::default());
        while let Some((&(author, _), _)) = self.records.range(from..).next() {
            let floor = self.admitted.get(&author).copied().unwrap_or_default();
            let mut last = self
                .released
                .get(&author)
                .copied()
                .unwrap_or_default()
                .max(floor);
            while let Some((&key, record)) = self
                .records
                .range((
                    std::ops::Bound::Excluded((author, last)),
                    std::ops::Bound::Included((author, Turn::MAX)),
                ))
                .next()
                .filter(|(key, _)| key.1.follows(last))
            {
                self.counts.push_visits += 1;
                if !self.pushing.contains(&key) {
                    if self.waits(key, record) {
                        break;
                    }
                    released.push((rank(&record.frame), key));
                }
                last = key.1;
            }
            self.released.insert(author, last);
            from = (author.saturating_add(1), Turn::default());
            if author == u32::MAX {
                break;
            }
        }
        released.sort_unstable();
        for (_, key) in released {
            self.pushing.insert(key);
            self.counts.pushed += 1;
            self.effects.push(Effect::Push {
                author: key.0,
                counter: key.1,
            });
        }
    }

    /// Whether the record `key` waits: handed to a neighbour, carried here while its author
    /// pushes it, standing on a record not admitted whose author is in the link set or whose
    /// record this end holds, or an own record standing on a row held unanswered.
    fn waits(&self, key: (u32, Turn), record: &Record) -> bool {
        if key.0 == self.me && self.handed.contains_key(&key.1) {
            return true;
        }
        let carried = key.0 != self.me && !self.kept.contains_key(&key) && !self.left(key.0);
        carried
            || record.frame.needs.iter().any(|need| {
                let at = Turn::new(need.draw, need.counter);
                let admitted = self
                    .admitted
                    .get(&need.author)
                    .is_some_and(|through| *through >= at);
                !admitted
                    && (!self.left(need.author) || self.records.contains_key(&(need.author, at)))
            })
            || (key.0 == self.me && self.standing.contains(&key.1))
    }

    /// Whether `author` left the link set: known by a note or by its frames the session holds,
    /// and no note maps it into the set.
    fn left(&self, author: u32) -> bool {
        (self.framed.contains(&author) || self.authors.contains_key(&author))
            && self
                .authors
                .get(&author)
                .is_none_or(|key| !self.reaches(key))
    }

    fn admit(&mut self, author: u32, counter: Turn) -> bool {
        let through = self.admitted.entry(author).or_default();
        if *through >= counter {
            return false;
        }
        *through = counter;
        let gone = (author, Turn::default())..=(author, counter);
        while let Some(key) = self.records.range(gone.clone()).next().map(|(key, _)| *key) {
            self.counts.admit_visits += 1;
            self.records.remove(&key);
        }
        while let Some(key) = self.pushing.range(gone.clone()).next().copied() {
            self.counts.admit_visits += 1;
            self.pushing.remove(&key);
        }
        while let Some(key) = self.kept.range(gone.clone()).next().map(|(key, _)| *key) {
            self.counts.admit_visits += 1;
            self.kept.remove(&key);
        }
        if author == self.me {
            let after = counter.after();
            self.handed = self.handed.split_off(&after);
            let standing = self.standing.split_off(&after);
            for gone in std::mem::replace(&mut self.standing, standing) {
                self.unwait(gone);
            }
            self.solo = self.solo.split_off(&after);
        }
        true
    }

    /// Whether a `rejected` its link brought is its author's: signed by the author's directory
    /// key, or carrying another frame the author signed at its turn; any other verdict needs no
    /// proof (docs/spec/sync/peers.yaml, Released, Signed).
    fn vouched(&self, verdict: &Verdict) -> bool {
        if !verdict.rejected {
            return true;
        }
        match &verdict.proof {
            None => false,
            Some(Proof::Signed(vouch)) => self.signers.get(&verdict.author).is_some_and(|key| {
                seal::said_by(
                    key,
                    &Verdict::statement(verdict.author, verdict.counter),
                    vouch,
                )
            }),
            Some(Proof::Forked(forked)) => {
                (forked.0.author, forked.0.turn()) == (verdict.author, verdict.counter)
                    && self.signed(&forked.0, &forked.1)
            }
        }
    }

    fn verdict(
        &mut self,
        store: &EmbeddedStore,
        verdict: Verdict,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        let key = (verdict.author, verdict.counter);
        // docs/spec/sync/peers.yaml, Released: this member's own record is decided by its own
        // deployment's answer alone, so a link's word on it is not taken, kept or sent on.
        if from.is_some() && verdict.author == self.me {
            return Ok(());
        }
        let Some(frame) = store.session().frame(verdict.author, verdict.counter)? else {
            match from {
                Some(from) if self.arrived.contains_key(&key) => {
                    let kept = self
                        .verdicts
                        .get(&key)
                        .is_some_and(|(held, _)| held.rejected);
                    if !kept {
                        self.counts.pending += 1;
                        self.verdicts.insert(key, (verdict, from));
                    }
                }
                _ => self.counts.unheld += 1,
            }
            return Ok(());
        };
        match (store.session().verdict(&frame)?, &verdict.proof) {
            (Some(Decided::Rejected(None)), Some(Proof::Signed(vouch))) if verdict.rejected => {
                store.session().vouch(key.0, key.1, vouch)?;
            }
            (Some(_), _) if from.is_some() => return Ok(()),
            (_, Some(Proof::Forked(forked))) if forked.0 == frame => {
                self.counts.unheld += 1;
                return Ok(());
            }
            _ => {
                if from.is_some() && matches!(verdict.proof, Some(Proof::Forked(_))) {
                    self.counts.equivocated += 1;
                }
                self.decide(store, &verdict)?;
            }
        }
        if (!verdict.rejected && verdict.inserts.is_empty())
            || (verdict.rejected && verdict.proof.is_none())
        {
            return Ok(());
        }
        let bytes = Message::Verdict(verdict).encode();
        for link in self.tree.clone() {
            if Some(link) != from {
                self.counts.verdicts += 1;
                self.send(link, bytes.clone());
            }
        }
        self.flush_all(store)
    }

    /// Queues `frame` for every link but `from` whose far end takes its author from this end and
    /// lacks it, with its barrier.
    fn forward(
        &mut self,
        store: &EmbeddedStore,
        frame: &Frame,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.exiled(frame.author) {
            return Ok(());
        }
        for link in self.opened_links() {
            if Some(link) == from {
                continue;
            }
            let Some(open) = self.ends.get(&link) else {
                continue;
            };
            let far = open.far.get(&frame.author).copied().unwrap_or_default();
            if !open.takes.contains(&frame.author) || far >= frame.turn() {
                continue;
            }
            let past = self.barrier(store, link, frame)?;
            let Some(open) = self.ends.get_mut(&link) else {
                continue;
            };
            open.far.insert(frame.author, frame.turn());
            self.counts.coalesced += open.queue.push(self.me, frame.clone(), past);
            self.flush(store, link)?;
        }
        Ok(())
    }

    /// `frame`'s barrier on `link`: of each other author, the last frame this end holds whose
    /// stamp is below the frame's and the far end is not known to hold, nor will before it; the
    /// author's frames are in stamp order, so the walk down from its last ends at the first below.
    fn barrier(
        &self,
        store: &EmbeddedStore,
        link: u32,
        frame: &Frame,
    ) -> Result<Barrier, StorageError> {
        let Some(open) = self.ends.get(&link) else {
            return Ok(Vec::new());
        };
        let mut past = Vec::new();
        for (author, (last, stamp)) in &self.held {
            let far = open.far.get(author).copied().unwrap_or_default();
            if *author == frame.author || *last <= far {
                continue;
            }
            if *stamp < frame.stamp {
                past.push((*author, *last));
                continue;
            }
            let mut at = *last;
            while let Some(earlier) = store.session().before(*author, at)? {
                if earlier.turn() <= far {
                    break;
                }
                if earlier.stamp < frame.stamp {
                    past.push((*author, earlier.turn()));
                    break;
                }
                at = earlier.turn();
            }
        }
        Ok(past)
    }

    /// docs/spec/sync/peers.yaml, Link: the far end takes each author's frames from this end past
    /// a counter: what this end holds past it streams in stamp order, each frame with its
    /// barrier, the walk over each other author's frames the far end lacks advancing with the
    /// stamps, then each frame as this end places it.
    fn take(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        take: &[(u32, Turn)],
    ) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        for (author, after) in take {
            self.known.insert(*author);
            open.takes.insert(*author);
            let far = open.far.entry(*author).or_default();
            *far = (*far).max(*after);
            let sent = open.sent.entry(*author).or_default();
            *sent = (*sent).max(*after);
        }
        let far = open.far.clone();
        let takes = open.takes.clone();
        let mut lacked = Vec::new();
        let mut others: BTreeMap<u32, Vec<(u64, Turn)>> = BTreeMap::new();
        for (author, (last, _)) in &self.held {
            let held = far.get(author).copied().unwrap_or_default();
            if *last <= held || self.exiled(*author) {
                continue;
            }
            let asked = take.iter().any(|(of, _)| of == author);
            for (mut frame, chain) in store.session().frames(*author, held)? {
                if *author == self.me && chain.is_none() {
                    store.replica().arm()?;
                    let seed = &self.seed;
                    match store
                        .session()
                        .send(frame.turn(), &mut |bytes| seed.framed(bytes))?
                    {
                        Some(sent) => frame = sent,
                        None => continue,
                    }
                }
                if asked {
                    lacked.push(frame);
                } else if !takes.contains(author) {
                    others
                        .entry(*author)
                        .or_default()
                        .push((frame.stamp, frame.turn()));
                }
            }
        }
        lacked.sort_unstable_by_key(rank);
        let mut at: BTreeMap<u32, usize> = BTreeMap::new();
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        for frame in lacked {
            let mut past = Vec::new();
            for (author, frames) in &others {
                let next = at.entry(*author).or_default();
                while frames
                    .get(*next)
                    .is_some_and(|(stamp, _)| *stamp < frame.stamp)
                {
                    *next += 1;
                }
                if let Some((_, counter)) = next.checked_sub(1).and_then(|last| frames.get(last)) {
                    past.push((*author, *counter));
                }
            }
            let far = open.far.entry(frame.author).or_default();
            *far = (*far).max(frame.turn());
            self.counts.coalesced += open.queue.push(self.me, frame, past);
        }
        self.flush(store, link)
    }

    /// Writes what `link`'s queue holds, while it takes bytes: each frame with the chain before
    /// it where the stream did not carry the frame before it, then each `left` owed.
    fn flush(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        if !open.writable || (open.queue.frames.is_empty() && open.owed.is_empty()) {
            return Ok(());
        }
        let frames = open.queue.take();
        let mut out = Vec::new();
        for (frame, past) in frames {
            let continues = open
                .sent
                .get(&frame.author)
                .is_some_and(|sent| frame.turn().follows(*sent));
            let prior = if continues {
                None
            } else if let Some(before) = frame.turn().before() {
                match store.session().chain(frame.author, before)? {
                    Some(chain) => Some(Prior::After(chain)),
                    None if frame.author == self.me => Some(Prior::First),
                    None => None,
                }
            } else {
                Some(Prior::First)
            };
            let Some(signature) = store.session().signature(frame.author, frame.turn())? else {
                continue;
            };
            open.sent.insert(frame.author, frame.turn());
            let (author, counter) = (frame.author, frame.turn());
            let decided = store
                .session()
                .verdict(&frame)?
                .and_then(|decided| told(author, counter, decided));
            let bytes = Message::Frame {
                prior,
                signature,
                frame,
                past,
            }
            .encode();
            self.counts.frames += 1;
            self.counts.frame_bytes += bytes.len() as u64;
            out.extend_from_slice(&bytes);
            if let Some(verdict) = decided {
                self.counts.verdicts += 1;
                out.extend_from_slice(&Message::Verdict(verdict).encode());
            }
        }
        if !open.owed.is_empty() {
            let left = std::mem::take(&mut open.owed)
                .into_iter()
                .map(|author| (author, open.sent.get(&author).copied().unwrap_or_default()))
                .collect();
            out.extend_from_slice(&Message::Left(left).encode());
        }
        open.writable = false;
        self.send(link, out);
        Ok(())
    }

    fn flush_all(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        for link in self.opened_links() {
            self.flush(store, link)?;
        }
        Ok(())
    }

    fn send(&mut self, link: u32, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.counts.bytes += bytes.len() as u64;
        self.counts.messages += 1;
        self.effects.push(Effect::Send { link, bytes });
    }

    /// docs/spec/sync/peers.yaml, Keyrings: the keyrings this end holds moved, told to every link.
    pub fn keyrings(&mut self, tips: Vec<Tip>) {
        if tips == self.tips {
            return;
        }
        self.tips = tips;
        for link in self.opened_links() {
            self.tips(link, false);
        }
    }

    /// docs/spec/sync/peers.yaml, Keyrings: this end's tips to `link`, `reply` when they answer
    /// the far end's, which answers them with records alone.
    pub fn tips(&mut self, link: u32, reply: bool) {
        if (self.tips.is_empty() && !reply) || !self.ends.contains_key(&link) {
            return;
        }
        self.counts.tips += 1;
        let bytes = Message::Tips {
            tips: self.tips.clone(),
            reply,
        }
        .encode();
        self.send(link, bytes);
    }

    /// docs/spec/sync/peers.yaml, Keyrings: key records the far end of `link` lacks.
    pub fn keys(&mut self, link: u32, records: Vec<Records>) {
        if records.is_empty() || !self.ends.contains_key(&link) {
            return;
        }
        let bytes = Message::Keys(records).encode();
        self.counts.keys += 1;
        self.counts.key_bytes += bytes.len() as u64;
        self.send(link, bytes);
    }

    /// The machine refuses or closes `link` for `event` and lets go of it, as an end would
    /// (docs/spec/sync/peers.yaml, Link: its waiting frames keep waiting; Carried: the records
    /// handed over it come back), so it takes nothing more of the link.
    fn part(&mut self, store: &EmbeddedStore, link: u32, event: Event) -> Result<(), StorageError> {
        self.counts.refused += 1;
        self.effects.push(Effect::Link { link, event });
        self.ended(store, link)
    }

    /// Whether the account log removed the device `key` (docs/spec/sync/peers.yaml, Members).
    #[must_use]
    pub fn exiles(&self, key: &Key) -> bool {
        self.removed.contains(key)
    }

    fn opened_links(&self) -> Vec<u32> {
        self.ends.keys().copied().collect()
    }

    /// This end's own note of its link to `peer`, sent to every link.
    /// docs/spec/sync/peers.yaml, Tree: its generation is a stamp of the store's clock, so a note
    /// this end makes after a restart replaces every note it made before.
    fn note(&mut self, store: &EmbeddedStore, peer: Key, open: bool) -> Result<(), StorageError> {
        let mut note = Note {
            from: self.key,
            author: self.me,
            to: peer,
            generation: store.session().note()?,
            open,
            signature: [0; 64],
        };
        note.signature = self.seed.said(&note.statement());
        self.heard(note.clone());
        let bytes = Message::Note(note).encode();
        for link in self.opened_links() {
            self.counts.notes += 1;
            self.send(link, bytes.clone());
        }
        Ok(())
    }

    /// Takes `note` where it is newer than the one held of its link and names no removed device;
    /// answers whether it was.
    fn heard(&mut self, note: Note) -> bool {
        if self.authors.insert(note.author, note.from) != Some(note.from) {
            self.epoch += 1;
        }
        self.known.insert(note.author);
        if self.removed.contains(&note.from) || self.removed.contains(&note.to) {
            return false;
        }
        let key = (note.from, note.to);
        if self
            .notes
            .get(&key)
            .is_some_and(|held| held.generation >= note.generation)
        {
            return false;
        }
        let (from, to) = (note.from, note.to);
        let open = note.open && self.notes.get(&(to, from)).is_some_and(|back| back.open);
        self.notes.insert(key, note);
        self.counts.heard += 1;
        if open {
            self.forest.insert(&from, &to);
        } else {
            self.forest.remove(&from, &to);
        }
        self.counts.tree_visits = self.forest.visits();
        true
    }

    /// Whether the forest's part holding this end reaches `key`.
    fn reaches(&self, key: &Key) -> bool {
        *key == self.key || self.hops.contains_key(key)
    }

    /// docs/spec/sync/peers.yaml, Tree: the link set is every link both its ends' notes say is
    /// open, its forest kept as each note moved it; a link of this end that joins the tree streams
    /// the far end's lack.
    fn retree(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let moved = std::mem::replace(&mut self.walked, self.forest.version) != self.forest.version;
        let before = moved.then(|| {
            let hops = self.forest.hops(&self.key);
            self.counts.tree_visits = self.forest.visits();
            std::mem::replace(&mut self.hops, hops)
        });
        let was = std::mem::take(&mut self.tree);
        self.toward.clear();
        for (link, open) in &self.ends {
            if self.forest.spans(&self.key, &open.peer) {
                self.tree.insert(*link);
                self.toward.entry(open.peer).or_insert(*link);
            }
        }
        if self.tell(before.as_ref(), &was) {
            self.counts.reask_visits += store.fields().reask()? as u64;
        }
        self.push();
        self.rechoose();
        self.flush_all(store)
    }

    /// Tells each tree neighbour what this end holds of each author who left the link set: of
    /// those who left since `hops` was walked, every neighbour, and of all of them, each link that
    /// joined the tree since `tree`, so an end choosing where to take a left author's frames knows
    /// what each neighbour holds of it. Answers whether an author whose frames this end holds left
    /// since `hops` was walked: its verdicts now reach this end only from the deployment, so the
    /// rows of other members it filed since the last ask are asked of the log
    /// (docs/spec/fields/log.yaml, Spent).
    fn tell(&mut self, hops: Option<&BTreeMap<Key, Key>>, tree: &BTreeSet<u32>) -> bool {
        let left = |key: Option<&Key>| key.is_none_or(|key| !self.reaches(key));
        let reached =
            |key: &Key| *key == self.key || hops.is_some_and(|hops| hops.contains_key(key));
        let mut all = Vec::new();
        let mut since = Vec::new();
        for (author, (counter, _)) in &self.held {
            let key = self.authors.get(author);
            if *author == self.me || *counter == Turn::default() || !left(key) {
                continue;
            }
            all.push((*author, *counter));
            if key.is_some_and(reached) {
                since.push((*author, *counter));
            }
        }
        for link in self.tree.clone() {
            let told = if tree.contains(&link) { &since } else { &all };
            if !told.is_empty() {
                self.send(link, Message::Holds(told.clone()).encode());
            }
        }
        !since.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Link: moves each author's upstream to the one `choose` names, a
    /// link still open first left and answered, a closed one at once; each `take` starts past
    /// what this end holds of the author and what the old link's `left` brought.
    fn rechoose(&mut self) {
        let authors: Vec<u32> = self
            .known
            .iter()
            .copied()
            .filter(|author| *author != self.me && !self.exiled(*author))
            .collect();
        self.counts.tree_visits += authors.len() as u64;
        let mut takes: BTreeMap<u32, Vec<(u32, Turn)>> = BTreeMap::new();
        let mut leaves: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for author in authors {
            let want = self.choose(author);
            match self.upstreams.get(&author).copied() {
                Some(Up::Leaving(_)) => {}
                Some(Up::Taking(link)) if Some(link) == want => {}
                Some(Up::Taking(link)) if self.ends.contains_key(&link) => {
                    leaves.entry(link).or_default().push(author);
                    self.upstreams.insert(author, Up::Leaving(link));
                }
                _ => {
                    self.upstreams.remove(&author);
                    if let Some(link) = want {
                        let held = self
                            .held
                            .get(&author)
                            .map_or_default(|(counter, _)| *counter);
                        let floor = self.floors.get(&author).copied().unwrap_or_default();
                        takes
                            .entry(link)
                            .or_default()
                            .push((author, held.max(floor)));
                        self.upstreams.insert(author, Up::Taking(link));
                    }
                }
            }
        }
        for (link, authors) in leaves {
            self.send(link, Message::Leave(authors).encode());
        }
        for (link, take) in takes {
            self.send(link, Message::Take(take).encode());
        }
    }

    /// The link this end takes `author`'s frames over: the tree's way toward a reached author;
    /// for one who left, the tree link it takes them over now, unless a tree neighbour holds
    /// more of it than that link and this end, then the one that holds the most (the least key
    /// of those).
    fn choose(&self, author: u32) -> Option<u32> {
        if let Some(key) = self.authors.get(&author)
            && self.reaches(key)
        {
            return self
                .hops
                .get(key)
                .and_then(|hop| self.toward.get(hop))
                .copied();
        }
        let mine = self
            .held
            .get(&author)
            .map_or_default(|(counter, _)| *counter);
        let far = |link: u32| {
            self.ends
                .get(&link)
                .and_then(|open| open.far.get(&author).copied())
                .unwrap_or_default()
        };
        let current = self
            .upstreams
            .get(&author)
            .map(|up| up.link())
            .filter(|link| self.tree.contains(link));
        let floor = current.map_or(mine, |link| far(link).max(mine));
        let best = self
            .tree
            .iter()
            .copied()
            .filter(|link| far(*link) > floor)
            .max_by_key(|link| {
                (
                    far(*link),
                    std::cmp::Reverse(self.ends.get(link).map(|open| open.peer)),
                )
            });
        best.or(current)
    }

    fn vector(store: &EmbeddedStore) -> Result<Vec<Entry>, StorageError> {
        store
            .session()
            .vector()?
            .into_iter()
            .map(|(author, turn)| {
                Ok(Entry {
                    author,
                    turn,
                    chain: store.session().chain(author, turn)?,
                })
            })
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
