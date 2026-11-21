//! The link machine (docs/spec/sync/peers.yaml, Link, Tree, Chain, Carried, Return, Held): one
//! session's links to its other members, advanced by its host's inputs (a link opened, bytes
//! arrived, a link takes bytes again, a link ended, the lane to the deployment rose or fell, a
//! record was queued, admitted or decided) and answering with effects (bytes for a link, a
//! refusal, a record to push, rows placement held), over the store's session. It keeps no timer:
//! every wait is a state an input ends (Principle 3).
//!
//! - `hello` carries the end's vector with each author's chain; its distance, the deployment's
//!   admissions as it heard them and the link notes it holds follow it;
//! - a link that joins the tree asks the far end for its vector and streams what it lacks in
//!   stamp order, which is causal; frames queued for a link that does not take bytes coalesce,
//!   each only under its own author's later frame;
//! - a record to push crosses a link only by custody or need, in format (a);
//! - a record waits to be pushed for its insert dependencies, until each is admitted, or its
//!   record arrives and is admitted, or a note names its author and its author leaves the link
//!   set.

mod tree;
pub mod wire;

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use storage::push::{Frame, Image, Push};
use storage::{EmbeddedStore, Given, Prior, StorageError};

use self::tree::Key;
use self::wire::{Entry, Message, Note, UNREACHED, Verdict};

/// A refusal of a link, each its QUIC application close code (docs/spec/sync/peers.yaml, Gated):
/// another contract and another schema the handshake refuses before the machine hears the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Identity,
    Limit,
}

impl Refusal {
    #[must_use]
    pub const fn code(self) -> u32 {
        match self {
            Self::Identity => 3,
            Self::Limit => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Bytes for a link's stream, in order.
    Send { link: u32, bytes: Vec<u8> },
    /// Close a link with the refusal's code.
    Refuse { link: u32, refusal: Refusal },
    /// Close a link whose stream does not decode (`EMBEDDED_INVARIANT`).
    Close { link: u32 },
    /// Push `author`'s record `counter` to the deployment now: this member's own from its outbox,
    /// another member's as carried.
    Push { author: u32, counter: u64 },
    /// docs/spec/sync/peers.yaml, Held: placement wrote these rows, `(table, id)`, which the
    /// watches holding them hold again by the placed rows' fingerprints.
    Held { rows: Vec<(String, String)> },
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
    pub notes: u64,
    pub refused: u64,
    pub pushed: u64,
}

/// A message bound: a frame or a carried record writes and takes no more than a Convex mutation
/// may (docs/spec/runtime/limits/), so a longer one is refused `limit`.
const BOUND: usize = value::Limits::BYTES_WRITTEN + value::Limits::FUNCTION_ARGUMENT_BYTES;

/// An author's cell: `(author, table, row, field)`.
type Cell = (u32, String, String, String);

/// Frames queued for a link that does not take bytes yet, coalesced: a frame every cell of which
/// a later queued frame of its author writes, and that inserts, deletes, needs and holds nothing,
/// is dropped. Only its author's later frame supersedes it, and only with no other author's frame
/// queued between them: the far end places a read's frames in one commit but a stream's reads
/// split anywhere, so a frame of another author placed after the dropped one never stands
/// without the frame its author held.
#[derive(Default)]
struct Queue {
    frames: Vec<Option<Frame>>,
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

const fn rank(frame: &Frame) -> (u64, u32, u64) {
    (frame.stamp, frame.author, frame.counter)
}

impl Queue {
    fn push(&mut self, frame: Frame) -> u64 {
        let (written, _) = cells(&frame);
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
            if slot
                .as_ref()
                .is_some_and(|earlier| cells(earlier).1 && rank(earlier) < rank(&frame))
            {
                *slot = None;
                dropped += 1;
            }
        }
        self.live.push(written.len());
        self.frames.push(Some(frame));
        dropped
    }

    fn take(&mut self) -> Vec<Frame> {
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
type Ranked = ((u64, u32, u64), (u32, u64));

struct Link {
    peer: Key,
    /// The far end's `hello` arrived.
    hello: bool,
    /// Whether the far end last said the link is in its tree: frames cross a link only while it is
    /// in both ends' trees (docs/spec/sync/peers.yaml, Tree).
    theirs: Theirs,
    /// This end's ask for the lack over the link.
    ask: Ask,
    /// This end said the link left its tree and the far end has not answered: frames arriving
    /// meanwhile crossed before the leave was heard.
    leaving: bool,
    /// A `lacked` owed the far end, written after the frames queued before it.
    owed: Option<bool>,
    /// What the far end holds or dropped as superseded, an author's last counter.
    far: BTreeMap<u32, u64>,
    /// The last counter of each author this end wrote to the stream.
    sent: BTreeMap<u32, u64>,
    /// The far end's distance to the deployment, not through this end.
    distance: u64,
    /// The distance this end last told it.
    told: u64,
    queue: Queue,
    writable: bool,
    buffer: Vec<u8>,
    /// Records this end sent it to push.
    carried: BTreeSet<(u32, u64)>,
}

/// The far end's word on the link's place in its tree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Theirs {
    Out,
    /// In its tree; `synced` once this end streamed it its lack from the vector its `have`
    /// brought, the link in both trees: only then is what it holds known, so only then is a frame
    /// forwarded to it, which could otherwise pass one it lacks.
    In {
        synced: bool,
    },
}

/// This end's ask for the far end's lack since the link joined its tree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Idle,
    /// The `have` is out, its `lacked` not yet in.
    Out,
    /// A `lacked` that streamed answered it.
    Took,
}

/// A record this member may push: its own, queued and not yet admitted, or another member's
/// it was handed by custody or need.
struct Record {
    frame: Frame,
    push: Push,
}

pub struct Links {
    me: u32,
    key: Key,
    lane: bool,
    ends: BTreeMap<u32, Link>,
    /// Every end's last note of each of its links, and this end's generation.
    notes: BTreeMap<(Key, Key), Note>,
    generation: u64,
    /// The member each author index names, from the notes.
    authors: BTreeMap<u32, Key>,
    /// The authors whose frames the session holds: each is known, though no note has named it
    /// since this end began, so one no link reaches has left (docs/spec/sync/peers.yaml, Return).
    framed: BTreeSet<u32>,
    tree: BTreeSet<u32>,
    reached: BTreeSet<Key>,
    /// The link whose `have` is out, its `lacked` not yet in: one at a time.
    asking: Option<u32>,
    /// The deployment's admission vector as this end heard it.
    admitted: BTreeMap<u32, u64>,
    records: BTreeMap<(u32, u64), Record>,
    pushing: BTreeSet<(u32, u64)>,
    verdicts: BTreeMap<(u32, u64), Verdict>,
    /// The link each author's frames last came over: the tree's way toward it.
    via: BTreeMap<u32, u32>,
    effects: Vec<Effect>,
    pub counts: Counts,
}

impl Links {
    /// The session's links as this end begins, its store's session open: none yet, each author
    /// whose frames the session holds known.
    pub fn open(
        store: &EmbeddedStore,
        me: u32,
        key: Key,
        lane: bool,
    ) -> Result<Self, StorageError> {
        Ok(Self {
            me,
            key,
            lane,
            ends: BTreeMap::new(),
            notes: BTreeMap::new(),
            generation: 0,
            authors: BTreeMap::from([(me, key)]),
            framed: store
                .session()
                .vector()?
                .into_iter()
                .map(|(author, _)| author)
                .collect(),
            tree: BTreeSet::new(),
            reached: BTreeSet::from([key]),
            asking: None,
            admitted: BTreeMap::new(),
            records: BTreeMap::new(),
            pushing: BTreeSet::new(),
            verdicts: BTreeMap::new(),
            via: BTreeMap::new(),
            effects: Vec::new(),
            counts: Counts::default(),
        })
    }

    pub fn effects(&mut self) -> std::vec::Drain<'_, Effect> {
        self.effects.drain(..)
    }

    /// The records this member holds to push, its own unadmitted among them.
    #[must_use]
    pub fn held(&self, author: u32, counter: u64) -> Option<&Push> {
        self.records
            .get(&(author, counter))
            .map(|record| &record.push)
    }

    /// The links in the tree, by their peers' keys.
    #[must_use]
    pub fn tree(&self) -> Vec<Key> {
        self.tree
            .iter()
            .filter_map(|link| self.ends.get(link).map(|link| link.peer))
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Members: a link to `peer` opened and its key is proven;
    /// `member` is whether the session's directory names it.
    pub fn opened(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        peer: Key,
        member: bool,
    ) -> Result<(), StorageError> {
        if !member {
            self.refuse(link, Refusal::Identity);
            return Ok(());
        }
        self.ends.insert(
            link,
            Link {
                peer,
                hello: false,
                theirs: Theirs::Out,
                ask: Ask::Idle,
                leaving: false,
                owed: None,
                far: BTreeMap::new(),
                sent: BTreeMap::new(),
                distance: UNREACHED,
                told: self.distance(Some(link)),
                queue: Queue::default(),
                writable: true,
                buffer: Vec::new(),
                carried: BTreeSet::new(),
            },
        );
        let hello = Message::Hello {
            vector: Self::vector(store)?,
        };
        self.counts.hellos += 1;
        let bytes = hello.encode();
        self.counts.hello_bytes += bytes.len() as u64;
        self.send(link, bytes);
        let held: Vec<Vec<u8>> = self
            .notes
            .values()
            .map(|note| Message::Note(note.clone()).encode())
            .collect();
        for bytes in held {
            self.counts.notes += 1;
            self.send(link, bytes);
        }
        self.note(peer, true);
        self.send(link, Message::Distance(self.distance(Some(link))).encode());
        if !self.admitted.is_empty() {
            let admitted = self.admitted.iter().map(|(a, c)| (*a, *c)).collect();
            self.send(link, Message::Admitted(admitted).encode());
        }
        self.retree(store)
    }

    /// A link ended, by either end or the transport.
    pub fn ended(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(gone) = self.ends.remove(&link) else {
            return Ok(());
        };
        if self.asking == Some(link) {
            self.asking = None;
        }
        self.note(gone.peer, false);
        self.retree(store)
    }

    /// A link takes bytes again.
    pub fn writable(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        if let Some(open) = self.ends.get_mut(&link) {
            open.writable = true;
        }
        self.flush(store, link)
    }

    /// The lane to the deployment rose or fell.
    pub fn lane(&mut self, up: bool) {
        self.lane = up;
        self.distances();
        self.custody();
        self.push();
    }

    /// This member queued its record `counter`, `push` as its outbox holds it: its frame takes
    /// its stamp (Stamp) and goes to every tree link that lacks it.
    pub fn queued(
        &mut self,
        store: &EmbeddedStore,
        counter: u64,
        push: Push,
    ) -> Result<(), StorageError> {
        let Some(frame) = store.session().send(counter)? else {
            return Ok(());
        };
        self.forward(store, &frame, None)?;
        self.records
            .insert((self.me, counter), Record { frame, push });
        self.custody();
        self.push();
        Ok(())
    }

    /// The deployment admitted `author`'s records through `counter`.
    pub fn admitted(&mut self, author: u32, counter: u64) {
        if !self.admit(author, counter) {
            return;
        }
        let message = Message::Admitted(vec![(author, counter)]).encode();
        for link in self.opened_links() {
            self.send(link, message.clone());
        }
        self.push();
    }

    /// The deployment decided this member's record `counter`: its verdict goes to the session.
    pub fn settled(
        &mut self,
        store: &EmbeddedStore,
        counter: u64,
        rejected: bool,
        inserts: Vec<(String, String, String)>,
    ) -> Result<(), StorageError> {
        let verdict = Verdict {
            author: self.me,
            counter,
            rejected,
            inserts,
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
        open.buffer.extend_from_slice(bytes);
        let buffer = std::mem::take(&mut open.buffer);
        let mut at = 0;
        let mut messages = Vec::new();
        let mut ended = None;
        while at < buffer.len() {
            let mut reader = value::Reader::new(buffer.get(at..).unwrap_or_default());
            let Ok(length) = reader.count() else {
                break;
            };
            if length > BOUND {
                ended = Some(Some(Refusal::Limit));
                break;
            }
            let start = at + reader.at();
            let Some(body) = buffer.get(start..start + length) else {
                break;
            };
            let Ok(message) = Message::decode(body) else {
                ended = Some(None);
                break;
            };
            messages.push(message);
            at = start + length;
        }
        if let Some(open) = self.ends.get_mut(&link) {
            open.buffer = buffer.get(at..).unwrap_or_default().to_vec();
        }
        let mut frames = Vec::new();
        let mut given = Vec::new();
        for message in messages {
            match message {
                Message::Frame { prior, frame } => {
                    if let Some(prior) = prior {
                        given.push(Given {
                            author: frame.author,
                            counter: frame.counter,
                            prior,
                        });
                    }
                    frames.push(frame);
                }
                other => {
                    self.place(store, link, &mut frames, &mut given)?;
                    self.message(store, link, other)?;
                }
            }
        }
        self.place(store, link, &mut frames, &mut given)?;
        match ended {
            Some(Some(refusal)) => self.refuse(link, refusal),
            Some(None) => {
                self.ends.remove(&link);
                self.effects.push(Effect::Close { link });
            }
            None => {}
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
            Message::Hello { vector } => self.hello(store, link, &vector),
            Message::Have { vector, tree } => self.have(store, link, &vector, tree),
            Message::Lacked { streamed } => {
                if self.asking == Some(link) {
                    self.asking = None;
                }
                if let Some(open) = self.ends.get_mut(&link) {
                    open.ask = if streamed { Ask::Took } else { Ask::Idle };
                }
                self.ask(store)
            }
            Message::Tree { tree, answer } => {
                let ours = self.tree.contains(&link);
                let Some(open) = self.ends.get_mut(&link) else {
                    return Ok(());
                };
                open.theirs = match (tree, open.theirs) {
                    (false, _) => Theirs::Out,
                    (true, Theirs::In { synced }) => Theirs::In { synced },
                    (true, Theirs::Out) => Theirs::In { synced: false },
                };
                if !tree && open.ask == Ask::Took {
                    open.ask = Ask::Idle;
                }
                if answer {
                    open.leaving = false;
                } else if !tree {
                    self.send(
                        link,
                        Message::Tree {
                            tree: ours,
                            answer: true,
                        }
                        .encode(),
                    );
                }
                self.ask(store)
            }
            Message::Frame { .. } => Ok(()),
            Message::Verdict(verdict) => self.verdict(store, verdict, Some(link)),
            Message::Distance(distance) => {
                if let Some(open) = self.ends.get_mut(&link) {
                    open.distance = distance;
                }
                self.distances();
                self.custody();
                Ok(())
            }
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
            Message::Carried { to, frame, push } => {
                self.carried(link, to, frame, *push);
                Ok(())
            }
            Message::Admitted(admitted) => {
                let mut moved = Vec::new();
                for (author, counter) in admitted {
                    if self.admit(author, counter) {
                        moved.push((author, counter));
                    }
                }
                if !moved.is_empty() {
                    let bytes = Message::Admitted(moved).encode();
                    for other in self.opened_links() {
                        if other != link {
                            self.send(other, bytes.clone());
                        }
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
        let verdicts: Vec<Vec<u8>> = self
            .verdicts
            .values()
            .map(|verdict| Message::Verdict(verdict.clone()).encode())
            .collect();
        for bytes in verdicts {
            self.counts.verdicts += 1;
            self.send(link, bytes);
        }
        self.distances();
        self.custody();
        self.push();
        Ok(())
    }

    /// The far end's vector as it stands now, and whether the link is in its tree: its lack
    /// streams from it while the link is in both trees, then `lacked` says whether it did.
    fn have(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        vector: &[Entry],
        tree: bool,
    ) -> Result<(), StorageError> {
        if !self.holds(store, link, vector)? {
            return Ok(());
        }
        let streamed = tree && self.tree.contains(&link);
        if let Some(open) = self.ends.get_mut(&link) {
            open.theirs = if tree {
                Theirs::In { synced: streamed }
            } else {
                Theirs::Out
            };
        }
        if streamed {
            self.lack(store, link)?;
        }
        if let Some(open) = self.ends.get_mut(&link) {
            open.owed = Some(streamed);
        }
        self.flush(store, link)?;
        self.ask(store)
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
            if let Some(mine) = store.session().chain(entry.author, entry.counter)?
                && mine != theirs
            {
                self.refuse(link, Refusal::Identity);
                return Ok(false);
            }
        }
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(false);
        };
        for entry in vector {
            let far = open.far.entry(entry.author).or_default();
            *far = (*far).max(entry.counter);
            let sent = open.sent.entry(entry.author).or_default();
            *sent = (*sent).max(entry.counter);
        }
        Ok(true)
    }

    /// Asks for the lack over the first link in both trees that has not brought it since it
    /// joined, while no other ask is out and every leave is answered: each ask carries the vector
    /// the lacks and the frames crossing a left link before it brought this end to, so no lack
    /// streams it a frame already on its way.
    fn ask(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        if self.asking.is_some() || self.ends.values().any(|open| open.leaving) {
            return Ok(());
        }
        let Some(link) = self.tree.iter().copied().find(|link| {
            self.ends
                .get(link)
                .is_some_and(|open| open.theirs != Theirs::Out && open.ask == Ask::Idle)
        }) else {
            return Ok(());
        };
        let bytes = Message::Have {
            vector: Self::vector(store)?,
            tree: true,
        }
        .encode();
        self.counts.hellos += 1;
        self.counts.hello_bytes += bytes.len() as u64;
        if let Some(open) = self.ends.get_mut(&link) {
            open.ask = Ask::Out;
        }
        self.asking = Some(link);
        self.send(link, bytes);
        Ok(())
    }

    /// Places the frames a read gathered in one commit, refusing the link on a fork, and sends
    /// each on along the tree.
    fn place(
        &mut self,
        store: &EmbeddedStore,
        link: u32,
        frames: &mut Vec<Frame>,
        given: &mut Vec<Given>,
    ) -> Result<(), StorageError> {
        if frames.is_empty() {
            return Ok(());
        }
        let taken = std::mem::take(frames);
        if !self.tree.contains(&link) && self.ends.get(&link).is_none_or(|open| !open.leaving) {
            self.counts.off_tree += taken.len() as u64;
        }
        let placed = store.session().place(&taken, given)?;
        given.clear();
        self.counts.duplicates += placed.skipped as u64;
        if !placed.forked.is_empty() {
            self.refuse(link, Refusal::Identity);
            return Ok(());
        }
        let mut rows = Vec::new();
        let mut known = false;
        for frame in &taken {
            if let Some(open) = self.ends.get_mut(&link) {
                let far = open.far.entry(frame.author).or_default();
                *far = (*far).max(frame.counter);
                let sent = open.sent.entry(frame.author).or_default();
                *sent = (*sent).max(frame.counter);
            }
            self.via.insert(frame.author, link);
            known |= self.framed.insert(frame.author);
            for image in &frame.images {
                let (Image::Value { table, row_id, .. } | Image::Deleted { table, row_id }) = image;
                rows.push((table.clone(), row_id.clone()));
            }
            self.forward(store, frame, Some(link))?;
            self.need(link, frame);
        }
        if placed.commit.is_some() && !rows.is_empty() {
            rows.sort_unstable();
            rows.dedup();
            self.effects.push(Effect::Held { rows });
        }
        let decided: Vec<Verdict> = taken
            .iter()
            .filter_map(|frame| self.verdicts.get(&(frame.author, frame.counter)))
            .filter(|verdict| verdict.author != self.me)
            .cloned()
            .collect();
        for verdict in &decided {
            self.decide(store, verdict)?;
        }
        if known {
            self.push();
        }
        Ok(())
    }

    /// Takes another author's verdict on a frame this member holds: a rejected record's cells go
    /// back, and each row it inserted is filed under its hosted id. A verdict that arrives before
    /// its frame is held and taken when the frame is placed.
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
            let commit = store.session().retract(verdict.author, verdict.counter)?;
            (commit, rows)
        } else if verdict.inserts.is_empty() {
            return Ok(());
        } else {
            let commit = store.session().adopt(&verdict.inserts)?;
            let rows = verdict
                .inserts
                .iter()
                .map(|(table, minted, _)| (table.clone(), minted.clone()))
                .collect();
            (commit, rows)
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
                .is_some_and(|through| *through >= need.counter)
            {
                continue;
            }
            self.carry(link, (need.author, need.counter), Some(frame.author));
        }
    }

    /// Sends the record `key` over `link`, once.
    fn carry(&mut self, link: u32, key: (u32, u64), to: Option<u32>) {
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
    fn carried(&mut self, link: u32, to: Option<u32>, frame: Frame, push: Push) {
        let key = (frame.author, frame.counter);
        if let Some(open) = self.ends.get_mut(&link) {
            open.carried.insert(key);
        }
        if self
            .admitted
            .get(&key.0)
            .is_some_and(|through| *through >= key.1)
        {
            return;
        }
        self.records.entry(key).or_insert(Record { frame, push });
        match to {
            Some(to) if to != self.me => {
                if let Some(&toward) = self.via.get(&to)
                    && toward != link
                {
                    self.carry(toward, key, Some(to));
                }
            }
            _ => self.custody(),
        }
        self.push();
    }

    /// docs/spec/sync/peers.yaml, Carried (custody): with this member's lane down, each record it
    /// holds that the deployment lacks goes to its one custodian, the tree neighbour no farther
    /// from the deployment nearest it (the least distance, then the least key), unless that
    /// neighbour holds it already, so one member pushes each record.
    fn custody(&mut self) {
        if self.lane {
            return;
        }
        let mine = self.distance(None);
        let Some(nearest) = self
            .tree
            .iter()
            .filter_map(|link| self.ends.get(link).map(|open| (*link, open)))
            .filter(|(_, open)| open.hello && open.distance <= mine)
            .min_by_key(|(_, open)| (open.distance, open.peer))
            .map(|(link, _)| link)
        else {
            return;
        };
        let keys: Vec<(u32, u64)> = self
            .records
            .keys()
            .filter(|(author, counter)| {
                self.admitted
                    .get(author)
                    .is_none_or(|through| *through < *counter)
            })
            .copied()
            .collect();
        for key in keys {
            self.carry(nearest, key, None);
        }
    }

    /// docs/spec/sync/peers.yaml, Return: with the lane up, each record this member holds that
    /// the deployment lacks is pushed in stamp order, once its insert dependencies are admitted,
    /// or their authors left the link set with no record of them here; an author is known by a
    /// note or by its frames the session holds, and every member the link set reaches is named
    /// by its own note, so a known author no note maps into the set has left; one neither names
    /// has not, so its dependants wait for the note; an author's records go one at a time, each
    /// once the one before it is admitted, so a custodian holding a later one waits for it.
    fn push(&mut self) {
        if !self.lane {
            return;
        }
        let mut order: Vec<Ranked> = self
            .records
            .iter()
            .filter(|(key, _)| {
                self.admitted
                    .get(&key.0)
                    .is_none_or(|through| *through < key.1)
            })
            .map(|(key, record)| (rank(&record.frame), *key))
            .collect();
        order.sort_unstable();
        let mut busy: BTreeSet<u32> = self.pushing.iter().map(|(author, _)| *author).collect();
        for (_, key) in order {
            if busy.contains(&key.0) {
                continue;
            }
            let Some(record) = self.records.get(&key) else {
                continue;
            };
            let waits = record.frame.needs.iter().any(|need| {
                let admitted = self
                    .admitted
                    .get(&need.author)
                    .is_some_and(|through| *through >= need.counter);
                let known =
                    self.framed.contains(&need.author) || self.authors.contains_key(&need.author);
                let left = known
                    && self
                        .authors
                        .get(&need.author)
                        .is_none_or(|key| !self.reached.contains(key));
                !admitted && (!left || self.records.contains_key(&(need.author, need.counter)))
            });
            busy.insert(key.0);
            let next = self.admitted.get(&key.0).copied().unwrap_or_default() + 1 == key.1;
            if waits || !next {
                continue;
            }
            self.pushing.insert(key);
            self.counts.pushed += 1;
            self.effects.push(Effect::Push {
                author: key.0,
                counter: key.1,
            });
        }
    }

    fn admit(&mut self, author: u32, counter: u64) -> bool {
        let through = self.admitted.entry(author).or_default();
        if *through >= counter {
            return false;
        }
        *through = counter;
        self.records
            .retain(|(of, at), _| *of != author || *at > counter);
        self.pushing
            .retain(|(of, at)| *of != author || *at > counter);
        true
    }

    fn verdict(
        &mut self,
        store: &EmbeddedStore,
        verdict: Verdict,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        let key = (verdict.author, verdict.counter);
        if self.verdicts.contains_key(&key) {
            return Ok(());
        }
        if from.is_some() {
            self.decide(store, &verdict)?;
        }
        let bytes = Message::Verdict(verdict.clone()).encode();
        if verdict.rejected || !verdict.inserts.is_empty() {
            self.verdicts.insert(key, verdict);
        }
        for link in self.tree.clone() {
            if Some(link) != from {
                self.counts.verdicts += 1;
                self.send(link, bytes.clone());
            }
        }
        self.flush_all(store)
    }

    /// Queues `frame` for every link in both trees but `from` whose far end lacks it; a far end
    /// that lacks a frame of its author before it is streamed its whole lack instead, which
    /// carries the frame in its causal place.
    fn forward(
        &mut self,
        store: &EmbeddedStore,
        frame: &Frame,
        from: Option<u32>,
    ) -> Result<(), StorageError> {
        for link in self.tree.clone() {
            if Some(link) == from {
                continue;
            }
            let Some(open) = self.ends.get_mut(&link) else {
                continue;
            };
            let far = open.far.get(&frame.author).copied().unwrap_or_default();
            if open.theirs != (Theirs::In { synced: true })
                || open.peer == self.authors.get(&frame.author).copied().unwrap_or_default()
                || far >= frame.counter
            {
                continue;
            }
            if far + 1 < frame.counter {
                self.lack(store, link)?;
                continue;
            }
            open.far.insert(frame.author, frame.counter);
            self.counts.coalesced += open.queue.push(frame.clone());
            self.flush(store, link)?;
        }
        Ok(())
    }

    /// Streams what the far end of `link` lacks, in stamp order.
    fn lack(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(open) = self.ends.get(&link) else {
            return Ok(());
        };
        let far = open.far.clone();
        let mut lacked = Vec::new();
        for (author, counter) in store.session().vector()? {
            let held = far.get(&author).copied().unwrap_or_default();
            if counter <= held {
                continue;
            }
            for (mut frame, _) in store.session().frames(author, held)? {
                if author == self.me && frame.stamp == 0 {
                    match store.session().send(frame.counter)? {
                        Some(sent) => frame = sent,
                        None => continue,
                    }
                }
                lacked.push(frame);
            }
        }
        lacked.sort_unstable_by_key(rank);
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        for frame in lacked {
            let far = open.far.entry(frame.author).or_default();
            *far = (*far).max(frame.counter);
            self.counts.coalesced += open.queue.push(frame);
        }
        self.flush(store, link)
    }

    /// Writes what `link`'s queue holds, while it takes bytes: each frame with the chain before
    /// it where the stream did not carry the frame before it.
    fn flush(&mut self, store: &EmbeddedStore, link: u32) -> Result<(), StorageError> {
        let Some(open) = self.ends.get_mut(&link) else {
            return Ok(());
        };
        if !open.writable || (open.queue.frames.is_empty() && open.owed.is_none()) {
            return Ok(());
        }
        let frames = open.queue.take();
        let mut out = Vec::new();
        for frame in frames {
            let before = frame.counter.saturating_sub(1);
            let continues = open.sent.get(&frame.author).copied() == Some(before);
            let prior = if continues {
                None
            } else if frame.counter == 1 {
                Some(Prior::First)
            } else {
                match store.session().chain(frame.author, before)? {
                    Some(chain) => Some(Prior::After(chain)),
                    None if frame.author == self.me => Some(Prior::First),
                    None => None,
                }
            };
            open.sent.insert(frame.author, frame.counter);
            let bytes = Message::Frame { prior, frame }.encode();
            self.counts.frames += 1;
            self.counts.frame_bytes += bytes.len() as u64;
            out.extend_from_slice(&bytes);
        }
        if let Some(streamed) = open.owed.take() {
            out.extend_from_slice(&Message::Lacked { streamed }.encode());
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

    fn refuse(&mut self, link: u32, refusal: Refusal) {
        self.counts.refused += 1;
        self.ends.remove(&link);
        self.effects.push(Effect::Refuse { link, refusal });
    }

    fn opened_links(&self) -> Vec<u32> {
        self.ends.keys().copied().collect()
    }

    /// This end's own note of its link to `peer`, sent to every link.
    fn note(&mut self, peer: Key, open: bool) {
        self.generation += 1;
        let note = Note {
            from: self.key,
            author: self.me,
            to: peer,
            generation: self.generation,
            open,
        };
        self.heard(note.clone());
        let bytes = Message::Note(note).encode();
        for link in self.opened_links() {
            self.counts.notes += 1;
            self.send(link, bytes.clone());
        }
    }

    /// Takes `note` where it is newer than the one held of its link; answers whether it was.
    fn heard(&mut self, note: Note) -> bool {
        self.authors.insert(note.author, note.from);
        let key = (note.from, note.to);
        if self
            .notes
            .get(&key)
            .is_some_and(|held| held.generation >= note.generation)
        {
            return false;
        }
        self.notes.insert(key, note);
        true
    }

    /// docs/spec/sync/peers.yaml, Tree: the link set is every link both its ends' notes say is
    /// open; a link of this end that joins the tree streams the far end's lack.
    fn retree(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let set = self.set();
        let spanning = tree::span(&set);
        self.reached = tree::reached(&set, &self.key);
        let before = std::mem::take(&mut self.tree);
        for (link, open) in &self.ends {
            let pair = if self.key < open.peer {
                (self.key, open.peer)
            } else {
                (open.peer, self.key)
            };
            if spanning.contains(&pair) {
                self.tree.insert(*link);
            }
        }
        let joined: Vec<u32> = self.tree.difference(&before).copied().collect();
        let left: Vec<u32> = before.difference(&self.tree).copied().collect();
        for link in left {
            if let Some(open) = self.ends.get_mut(&link) {
                if let Theirs::In { synced } = &mut open.theirs {
                    *synced = false;
                }
                if open.ask == Ask::Took {
                    open.ask = Ask::Idle;
                }
                open.leaving = true;
                self.send(
                    link,
                    Message::Tree {
                        tree: false,
                        answer: false,
                    }
                    .encode(),
                );
            }
        }
        for link in joined {
            if self.ends.contains_key(&link) {
                self.send(
                    link,
                    Message::Tree {
                        tree: true,
                        answer: false,
                    }
                    .encode(),
                );
            }
        }
        self.ask(store)?;
        self.distances();
        self.custody();
        self.push();
        Ok(())
    }

    /// The open links both ends' notes name, each as its two keys in order.
    fn set(&self) -> BTreeSet<(Key, Key)> {
        self.notes
            .iter()
            .filter(|((from, to), note)| {
                from < to
                    && note.open
                    && self.notes.get(&(*to, *from)).is_some_and(|back| back.open)
            })
            .map(|(pair, _)| *pair)
            .collect()
    }

    /// The spanning tree this end holds, each link as its two keys in order.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn spanning(&self) -> BTreeSet<(Key, Key)> {
        tree::span(&self.set())
    }

    /// The distance this end tells `link`, or its own with none: 1 with the lane up, else one
    /// past its nearest tree neighbour's but `link`.
    fn distance(&self, link: Option<u32>) -> u64 {
        if self.lane {
            return 1;
        }
        self.tree
            .iter()
            .filter(|other| Some(**other) != link)
            .filter_map(|other| self.ends.get(other))
            .filter(|open| open.hello)
            .map(|open| open.distance)
            .min()
            .map_or(UNREACHED, |nearest| nearest.saturating_add(1))
    }

    fn distances(&mut self) {
        for link in self.opened_links() {
            let told = self.distance(Some(link));
            let Some(open) = self.ends.get_mut(&link) else {
                continue;
            };
            if open.told == told || !open.hello {
                continue;
            }
            open.told = told;
            self.send(link, Message::Distance(told).encode());
        }
    }

    fn vector(store: &EmbeddedStore) -> Result<Vec<Entry>, StorageError> {
        store
            .session()
            .vector()?
            .into_iter()
            .map(|(author, counter)| {
                Ok(Entry {
                    author,
                    counter,
                    chain: store.session().chain(author, counter)?,
                })
            })
            .collect()
    }
}
