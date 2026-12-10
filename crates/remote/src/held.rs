//! The replication driver's side of hybrid H (arch/writers build5.md, lane 8): one writer's held
//! collaborative fields (`storage::held`), the call it has on the wire, and the subscriptions its
//! state holds open. One call is on the wire at a time and the next goes on its answer
//! (docs/spec/sync/push.yaml, Serial); nothing in sending waits on a fold or a feed. A call is
//! the longest prefix of the writer's records whose runs fit Convex's 1 s at the user Line, whose
//! runs fit its contexts and its predicted time the system Line, and whose field rows fit a
//! document; a closed call goes again in halves, and a record answered not run goes first, its
//! row unchanged (C9, §1). A pending record leaves pending only by its field's status and the
//! writer's markers, at a transition at or past its push's commit `ts` (§3), and its overlay drops
//! once the device's chunks are at that transition. A field is keyed only against a chunk answer
//! (§2.3), and the chunk subscription is open while the page's pair is not the answer's (§2.4):
//! the driver carries it on the wire (`driver/held.rs`), each page's pair read from the page
//! answers the rows lane already lands.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use sequence::Writer;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Content, Edited};
use sequence::chunk::items::{Ids, Index};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::keyed::{Directory, Slots};
use sequence::chunk::map::Map;
use sequence::chunk::op::{Followed, Op};
use sequence::chunk::router::Router;
use sequence::chunk::text::Span;
use sequence::chunk::values::{Valued, Values};
use storage::held::{
    Chars, Containers, Dot, Field, Head, Mutation, Phase, Place, ROW_BOUND, State, Unkeyed,
};
pub use storage::held::{Pair, Version};
use value::{Hex, Reader, Value};

use crate::error::RemoteError;

type Out<T> = Result<T, RemoteError>;

#[cold]
#[optimize(size)]
#[inline(never)]
fn broken(what: &str) -> RemoteError {
    RemoteError::Protocol(format!("held: {what}"))
}

/// A field as the page answers it: the row's version entry and its value's digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Page {
    pub row: Option<Version>,
    pub digest: u128,
}

/// A chunk answer: "no control", or the adopted documents that differ from the device's
/// version, the maps of the incarnations re-keyed since it, and the writer's index in the field's
/// dictionary once a fold gave it one. Each container comes as its address, router and shelves
/// (a list's or tree's id index, a keyed one's directory), the root's first; a document by its
/// number, which only the container that names it reads.
#[derive(Clone, Debug)]
pub enum Chunks {
    Unstarted {
        page: Page,
        /// On a push's answer of a field it held bare (docs/spec/fields/log.yaml, Born), the index
        /// the deployment's judge gave the pusher, which the `_id`s of the items it inserted name.
        own: Option<u32>,
    },
    Started {
        control: Version,
        /// The 16 B digest of the value the field's first state was born from
        /// (docs/spec/fields/log.yaml, Unlanded).
        seed: u128,
        page: Page,
        /// The writer the subscription asked as, and its index once a fold gave it one.
        writer: Writer,
        own: Option<u32>,
        /// What each member writer the asker named answers on the chunks' own snapshot.
        members: Vec<Named>,
        /// The asking writer's status on the chunks' own snapshot: none where every row of its
        /// is folded into them.
        status: Option<Status>,
        /// The asking writer's admission as its markers read names it at the answer's transition;
        /// none where the deployment admitted none of its pushes, and on a push's own answer, whose
        /// push it is.
        admitted: Option<Box<Admitted>>,
        landing: Delivery,
    },
}

/// What a started answer lands: the documents past the device's version, or the folds that
/// wrote them (docs/spec/fields/log.yaml, Follow).
#[derive(Clone, Debug)]
pub enum Delivery {
    Chunks {
        containers: Vec<Shape>,
        docs: Vec<(u32, Vec<u8>)>,
        maps: Vec<Map>,
        /// The row's value in place of the chunks while the deployment holds the field raw
        /// (docs/spec/fields/log.yaml, Raw).
        raw: Option<Box<Value>>,
    },
    Folds(Vec<Kept>),
}

/// A fold the deployment kept: its version's counter, the incarnation counter it numbered new
/// chunks from, and the records it applied in order with its fronts.
#[derive(Clone, Debug)]
pub struct Kept {
    pub counter: u32,
    pub next: Inc,
    pub followed: Followed,
}

/// What a member writer a push named answers on the chunks' own snapshot, as a status read of it
/// does (docs/spec/sync/peers.yaml, Indexed, Released): the writer as the push spelled it, its
/// status and its admission.
#[derive(Clone, Debug)]
pub struct Named {
    pub writer: String,
    pub status: Option<Status>,
    pub admission: Admission,
}

/// A writer's admission as its markers read names it: the push through which it is decided, by
/// which a device holding no answer through it tells a copy's rows may stand in the chunks
/// (docs/spec/sync/reclaim.yaml, Wait), and the least clock its next record may mint from
/// (docs/spec/sync/reclaim.yaml, Ahead).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admitted {
    pub ready: u64,
    pub clock: u64,
}

/// A container of a chunk answer: its address, router and shelves.
#[derive(Clone, Debug)]
pub struct Shape {
    pub address: Vec<String>,
    pub router: Router,
    pub shelves: Option<Vec<u8>>,
}

/// A (writer, field)'s first own unfolded row: its first counter, and the last record of it a
/// narrowed fold folded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub counter: i64,
    pub through: Option<i64>,
}

/// A fold's refusal of records it could not apply (build3.md §1).
#[derive(Clone, Debug)]
pub struct Marker {
    pub id: u64,
    pub writer: Writer,
    pub field: String,
    pub flipped: Vec<(i64, Code)>,
}

/// The lexicon codes a held record is refused with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Invariant,
    Rejected,
    LimitExceeded,
}

impl Code {
    /// The code a store's refusal of a held record names.
    #[must_use]
    pub const fn refusing(refusal: &storage::StorageError) -> Self {
        match refusal {
            storage::StorageError::Inadmissible(storage::Refusal::LimitExceeded, _) => {
                Self::LimitExceeded
            }
            storage::StorageError::Invariant(_) => Self::Invariant,
            _ => Self::Rejected,
        }
    }

    /// The code a held record the store kept as a `rejected` revision under `rejection` names.
    #[must_use]
    pub const fn rejecting(rejection: storage::Rejection) -> Self {
        match rejection {
            storage::Rejection::Inadmissible(storage::Refusal::LimitExceeded) => {
                Self::LimitExceeded
            }
            _ => Self::Rejected,
        }
    }

    /// The rejection a record refused with this code is kept as a `rejected` revision under.
    #[must_use]
    pub const fn rejection(self) -> storage::Rejection {
        match self {
            Self::LimitExceeded => {
                storage::Rejection::Inadmissible(storage::Refusal::LimitExceeded)
            }
            Self::Rejected | Self::Invariant => storage::Rejection::Rejected,
        }
    }

    /// The code a refusal names on the wire, if it is one a held record is refused with.
    #[must_use]
    pub fn decode(code: &str) -> Option<Self> {
        match code {
            "EMBEDDED_INVARIANT" => Some(Self::Invariant),
            "EMBEDDED_REJECTED" => Some(Self::Rejected),
            "limitExceeded" | "EMBEDDED_INADMISSIBLE" => Some(Self::LimitExceeded),
            _ => None,
        }
    }

    /// The refusal as a push error carries it, `code: message`.
    #[must_use]
    pub const fn stated(self) -> &'static str {
        match self {
            Self::Invariant => value::Stated::EMBEDDED_INVARIANT,
            Self::Rejected => value::Stated::EMBEDDED_REJECTED,
            Self::LimitExceeded => value::Stated::EMBEDDED_INADMISSIBLE_LIMIT_EXCEEDED,
        }
    }
}

/// What a status read for a member's placed record answers beside the status: the record its
/// writer's pushes are decided through, none before its first (docs/spec/sync/peers.yaml,
/// Released), the writer's index in the field's dictionary (docs/spec/sync/peers.yaml,
/// Indexed), the writer that succeeded it (docs/spec/sync/peers.yaml, Moved), and whether the
/// deployment sealed the writer, admitting nothing more of it (docs/spec/sync/reclaim.yaml,
/// Sealed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub ready: Option<u64>,
    pub index: Option<u32>,
    pub next: Option<Next>,
    pub sealed: bool,
}

/// docs/spec/sync/peers.yaml, Moved: the writer whose push 0 took over the asked writer's push
/// `from`, its rotation moving every later record of it there, and what that writer's status of
/// the field answers on the same snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Next {
    pub writer: Writer,
    pub from: u64,
    pub status: Option<Status>,
    pub ready: Option<u64>,
    pub index: Option<u32>,
}

/// The results of one transition of the session, every one valid at its version (Convex's
/// `Transition`): the page's pairs, the open chunk subscriptions' answers, the status queries'
/// and the markers'.
#[derive(Clone, Debug, Default)]
pub struct Transition {
    pub ts: u64,
    pub pages: Vec<(String, Page)>,
    /// The value a page answer named of a held field, beside its digest, where the field's read
    /// named a seed of another value (docs/spec/fields/log.yaml, Unlanded).
    pub rows: Vec<(String, u128, Value)>,
    pub chunks: Vec<(String, Chunks)>,
    /// Each status read's answer: the writer's status of the field, and what a read for a
    /// member's placed record names beside it.
    pub status: Vec<(Writer, String, Option<Status>, Admission)>,
    pub markers: Vec<Marker>,
    /// The fields whose chunk read is open and answered, its answer still valid at this
    /// transition though it moved none.
    pub current: Vec<String>,
    /// The fields whose chunk read the deployment refused.
    pub refused: Vec<String>,
}

/// A call: its records in order, each with its field and rows (one a container it changed), the
/// pair each field row keyed against, its runs, the markers it forgets, and whether it fences
/// before the wire.
#[derive(Clone, Debug)]
pub struct Call {
    pub writer: Writer,
    pub records: Vec<(String, i64, Vec<Edited>)>,
    pub pairs: Vec<(String, Pair)>,
    pub runs: Vec<usize>,
    pub forget: Vec<u64>,
    pub fence: bool,
    /// The check reads every chunk: the call's last attempt was answered `unread`.
    pub whole: bool,
    /// The writers of the placed records this device holds unfolded, whose status and index the
    /// call's chunks name (docs/spec/sync/peers.yaml, Indexed, Released).
    pub members: Vec<Writer>,
}

/// How the deployment answered a record of a call that ran.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Applied,
    /// Logged as its ops and then a correction under the deployment author (C10), which the
    /// field's chunks read answers.
    Replaced,
    /// Its handler kept what it read: logged with its ops retracted, a no-op as Convex lands a
    /// handler that writes nothing, so the record leaves the view once the rows it wrote are
    /// released (docs/spec/fields/log.yaml, Prepared).
    Retracted,
    Refused(Code),
    /// Room ended the call before it, or a resend's receipts ended before it: it goes first in
    /// the next call as minted (§1).
    NotRun,
}

#[derive(Clone, Debug)]
pub enum Answer {
    /// The call ran: each record's verdict in the call's order, at the push's commit `ts`, and
    /// each held field it held bare, answered unstarted at that commit; a field's started chunks
    /// land by its chunks read alone (docs/spec/fields/merge.yaml, Holds).
    Ran {
        ts: u64,
        verdicts: Vec<Verdict>,
        chunks: Vec<(String, Chunks)>,
    },
    /// Nothing was logged and the writer is retired (sync/reclaim.yaml).
    Reclaimed,
    /// A correction needed chunks the check did not read: nothing ran, and the call goes again
    /// with the check reading every chunk.
    Unread,
    /// The push lane sends the call's records again as it sizes them: nothing was logged, and
    /// every record stays minted, byte for byte (docs/spec/sync/push.yaml, Untyped).
    Kept,
}

/// A record that left pending.
#[derive(Clone, Debug, PartialEq)]
pub enum Settled {
    /// Refused: the field's view once it held the record, and the mutation that carried it, which
    /// keep it as a `rejected` revision (docs/spec/fields/log.yaml, Settled).
    Refused {
        field: String,
        counter: i64,
        code: Code,
        shown: Value,
        mutation: Mutation,
    },
    Folded {
        field: String,
        counter: i64,
    },
    /// Answered `replaced` with a correction: applied as Head, the field's view once it held the
    /// record kept as a revision of the mutation that carried it, naming no code
    /// (docs/spec/mutations/revisions.yaml, Archive).
    Replaced {
        field: String,
        counter: i64,
        shown: Value,
        mutation: Mutation,
    },
}

/// What a call holds at most (build4.md §10): runs at the user Line of Convex's 1 s, the call at
/// the system Line of its 15 s, and contexts within the push's 64.
#[derive(Clone, Copy, Debug)]
pub struct Lines {
    /// Predicted user time a run holds, in microseconds.
    pub run: u64,
    /// Predicted user time a call holds, in microseconds.
    pub call: u64,
    pub contexts: u32,
    /// Contexts a run opens: its rows read, its transport, its log.
    pub per_run: u32,
    /// Contexts a call holds back: its check, and a refusal's two.
    pub held_back: u32,
}

impl Default for Lines {
    fn default() -> Self {
        Self {
            run: 800_000,
            call: 12_000_000,
            contexts: 64,
            per_run: 3,
            held_back: 3,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Tracked {
    /// Another member's placed record's author, by its place; 0 for an own record.
    author: u32,
    writer: Writer,
    /// The writer its frame named, which a move re-keys `writer` from but never this: what this
    /// member holds the placed record's items under (docs/spec/sync/peers.yaml, Indexed).
    framed: Writer,
    /// The commit an own record's push answered at; none for another member's placed record,
    /// which no answer of this device's names.
    ts: Option<u64>,
    /// The transition whose status showed it folded.
    folded: Option<u64>,
    /// A placed record's push, by its author's record counter, which its status read names.
    record: u64,
    /// The frames its author's earlier writers took, its own rotations among them: its frame is
    /// `record + moved + 1` (docs/spec/sync/peers.yaml, Stamp, Moved).
    moved: u64,
    /// An own record answered retracted, which leaves the view at [`Held::retract`], never at a
    /// fold.
    retracted: bool,
}

impl Tracked {
    /// An own record pushed under `writer`, its push answered at `ts`.
    const fn own(writer: Writer, ts: u64, folded: Option<u64>) -> Self {
        Self {
            author: 0,
            writer,
            framed: writer,
            ts: Some(ts),
            folded,
            record: 0,
            moved: 0,
            retracted: false,
        }
    }

    /// Whether a read at `ts` judges it: an own record's at or after its push's commit, a placed
    /// one's whenever its status says the push was decided.
    fn judged(&self, ts: u64) -> bool {
        match self.ts {
            Some(at) => at <= ts,
            None => false,
        }
    }
}

/// The held fields a driver mints from and lands into, by reference: the store's.
pub type Fields = BTreeMap<String, Field>;

fn field<'f>(fields: &'f mut Fields, name: &str) -> Out<&'f mut Field> {
    fields.get_mut(name).ok_or_else(|| broken("a held field"))
}

/// How many of `chosen` go: up to the first record of a field past what its row holds.
fn fit(
    fields: &mut Fields,
    counts: &BTreeMap<String, usize>,
    chosen: &[(u64, String, i64)],
) -> Out<usize> {
    let mut cut = chosen.len();
    for (name, count) in counts {
        let fits = field(fields, name)?.size(ROW_BOUND)?.min(*count);
        if fits < *count {
            let mut seen = 0;
            for (at, (_, field, _)) in chosen.iter().enumerate() {
                if field == name {
                    if seen == fits {
                        cut = cut.min(at);
                        break;
                    }
                    seen += 1;
                }
            }
        }
    }
    Ok(cut)
}

/// `name`'s record `counter` refused with `code`: it leaves the view, which shows it until then;
/// none when the field holds it no more.
fn refused(fields: &mut Fields, name: &str, counter: i64, code: Code) -> Out<Option<Settled>> {
    let settled = refusal(fields, name, counter, code)?;
    if settled.is_some() {
        field(fields, name)?.refuse(&[counter])?;
    }
    Ok(settled)
}

/// What [`refused`] settles, the record still in the view: its image is the view as it showed once
/// the record was written, which refusing the records before it keeps, so a call's refusals read
/// their images first and leave in one batch per field.
fn refusal(fields: &mut Fields, name: &str, counter: i64, code: Code) -> Out<Option<Settled>> {
    let held = field(fields, name)?;
    let Some(mutation) = held.record(counter).map(|record| record.mutation.clone()) else {
        return Ok(None);
    };
    let shown = held.image(counter)?;
    Ok(Some(Settled::Refused {
        field: name.to_owned(),
        counter,
        code,
        shown,
        mutation,
    }))
}

/// `name`'s record `counter` answered `replaced`: the view it showed, which it keeps showing until
/// the correction lands; none when the field holds it no more.
fn replaced(fields: &mut Fields, name: &str, counter: i64) -> Out<Option<Settled>> {
    let held = field(fields, name)?;
    let Some(mutation) = held.record(counter).map(|record| record.mutation.clone()) else {
        return Ok(None);
    };
    Ok(Some(Settled::Replaced {
        field: name.to_owned(),
        counter,
        shown: held.image(counter)?,
        mutation,
    }))
}

/// The index the view held a bare push's items under, and the one its answer named them under
/// (docs/spec/fields/log.yaml, Born).
type Respelled = (u32, u32);

/// What this writer holds of a field beside the field itself.
struct Hold {
    /// The control version the head stands at, which the field's records key against and its
    /// chunk read asks past, beside the page the last applied chunk answer read; none before the
    /// first. A raw answer lands no chunks, so it keeps the version before it, none where the head
    /// holds at most its seed (docs/spec/fields/log.yaml, Raw).
    answered: Option<(Option<Version>, Page)>,
    page: Option<Page>,
    /// The transition a page answer last moved `page` at.
    paged: u64,
    /// The deployment refused the field's chunk read since an answer last landed, which ends a
    /// record's wait on it (docs/spec/fields/log.yaml, Unlanded).
    refused: bool,
    /// The last transition a chunk answer landed at: a pending record drops only once one has
    /// landed at or past the transition its status showed it folded, for a page pair an outside
    /// write restored can read as current while the chunks are not (build5.md §2.5).
    chunked: u64,
    /// The last chunk answer's writer, `ts` and that writer's status on its snapshot: a record
    /// committed by then is in those chunks exactly when that status shows it folded, whichever
    /// of the record's answer and the chunks lands first.
    landed: Option<(Writer, u64, Option<Status>)>,
    pending: BTreeMap<Dot, Tracked>,
    /// A refusal asked for the chunks again (§2.5).
    ask: bool,
    /// docs/spec/fields/log.yaml, Unlanded: the row's value a page answer last named, beside its
    /// digest, while it is not the value the field's head was seeded from, and the index a bare
    /// push's answer named its pusher's items under in it, beside the index the view held them
    /// under.
    row: Option<(u128, Value, Option<Respelled>)>,
    /// docs/spec/sync/reclaim.yaml, Wait: the last chunk answer, read at its `ts`, held back
    /// while it may hold a copy's rows at a record of the field still unanswered.
    deferred: Option<(Chunks, u64)>,
    /// docs/spec/sync/peers.yaml, Released: the status reads of the field a transition answered
    /// while its chunks wait, each placed record they decide leaving pending in the transition
    /// that lands those chunks, never before.
    statused: Vec<(Writer, Option<Status>, Admission)>,
    /// docs/spec/fields/log.yaml, Flipped: each own record a marker refused before its push's
    /// answer landed, by counter, with the code and the marker, which its answer refuses.
    flips: BTreeMap<i64, (Code, u64)>,
    /// docs/spec/sync/reclaim.yaml, Owners: the retired writers a record of the field waits on
    /// to be named, whose status is read for its index until a dictionary names them or a status
    /// shows none will.
    naming: BTreeSet<Writer>,
    rooms: Roomed,
    /// The greatest `ts` a chunk answer landed at, or the field's open chunk read was current at:
    /// the commit the field's chunks hold every decided record through.
    fresh: u64,
}

/// docs/spec/sync/peers.yaml, Ranked, Indexed: the room records a field holds, kept so an answer
/// costs the records leaving, never every record held.
#[derive(Clone, Debug, Default)]
struct Roomed {
    /// Each record by its dot, its writer and, once a landing's marks decided it or a switch held
    /// it out, the commit `ts` of the transition that told it, which it leaves at once chunks read
    /// at or past it land. No status, marker or push counter decides one.
    records: BTreeMap<Dot, (Writer, Option<u64>)>,
    /// The told records by `ts`.
    told: BTreeSet<(u64, Dot)>,
    /// How many records each writer holds.
    writers: BTreeMap<Writer, usize>,
    /// The writers of held records whose status is read for the index the field's dictionary
    /// gives them, until one names it.
    unnamed: BTreeSet<Writer>,
}

impl Roomed {
    /// The record `dot` of `writer` placed, untold; a writer it held no record of is unnamed.
    fn place(&mut self, dot: Dot, writer: Writer) {
        let known = self.writers.contains_key(&writer);
        let was = self.records.insert(dot, (writer, None));
        if let Some((_, Some(ts))) = was {
            self.told.remove(&(ts, dot));
        }
        match was {
            Some((held, _)) if held == writer => {}
            Some((held, _)) => {
                self.release(held);
                *self.writers.entry(writer).or_default() += 1;
            }
            None => *self.writers.entry(writer).or_default() += 1,
        }
        if !known {
            self.unnamed.insert(writer);
        }
    }

    /// One record of `writer` gone: a writer left holding none waits on no name.
    fn release(&mut self, writer: Writer) {
        if let Some(count) = self.writers.get_mut(&writer) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.writers.remove(&writer);
                self.unnamed.remove(&writer);
            }
        }
    }

    /// The record `dot` told decided at `ts`, where it is held and was not told before.
    fn tell(&mut self, dot: Dot, ts: u64) {
        if let Some((_, told @ None)) = self.records.get_mut(&dot) {
            *told = Some(ts);
            self.told.insert((ts, dot));
        }
    }

    /// The record `dot` let go, where it is held.
    fn take(&mut self, dot: Dot) {
        if let Some((writer, told)) = self.records.remove(&dot) {
            if let Some(ts) = told {
                self.told.remove(&(ts, dot));
            }
            self.release(writer);
        }
    }

    /// Whether a record told waits on chunks.
    fn telling(&self) -> bool {
        !self.told.is_empty()
    }

    /// The told records chunks read at `fresh` hold, or every told record where `refused`, let go.
    fn leaving(&mut self, fresh: u64, refused: bool) -> Vec<Dot> {
        let kept = match fresh.checked_add(1).filter(|_| !refused) {
            Some(after) => self.told.split_off(&(after, Dot::own(i64::MIN))),
            None => BTreeSet::new(),
        };
        let left = std::mem::replace(&mut self.told, kept);
        let dots: Vec<Dot> = left.into_iter().map(|(_, dot)| dot).collect();
        #[cfg(feature = "counters")]
        crate::ROOMED_VISITED.fetch_add(
            u64::try_from(dots.len()).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
        for dot in &dots {
            self.take(*dot);
        }
        dots
    }
}

/// docs/spec/sync/reclaim.yaml, Wait: how a chunk answer of the current writer lands, by its
/// admission against the answers the device holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admits {
    /// The device holds an answer through its admission, or the answer is no current writer's:
    /// it lands, taking the writer's index where it names it.
    Own,
    /// Admitted past the answers the device holds while the field holds no unanswered record:
    /// the rows past them may be a copy's, so it lands as any writer's, its index untaken.
    Any,
    /// Admitted past the answers the device holds while the field holds a record still
    /// unanswered, which a copy's row may stand at: it waits for that answer or the rotation.
    Wait,
}

/// What the status of a placed record's author shows: folded where the writer's first unfolded
/// row of the field is past it, or where it holds none and its push was decided
/// (docs/spec/sync/peers.yaml, Released).
fn placed_folds(status: Option<&Status>, decided: bool, counter: i64) -> bool {
    match status {
        Some(status) => folds(Some(status), counter),
        None => decided,
    }
}

impl Hold {
    /// A status of `writer` answered `admission`: the writer, of each member whose placed records
    /// it pushes as their frames named it, holds its index (docs/spec/sync/peers.yaml, Indexed)
    /// and is decided through its push (docs/spec/sync/peers.yaml, Released), apart from any
    /// other writer of the same member, counted as its frames count it: a
    /// record a rotation moved by `moved` is its frame's push less `moved`, and a writer a
    /// successor took over from `from` decides none of its pushes from there (Moved). A sealed
    /// writer admits nothing past its decided push, so each placed record of it past that push
    /// never runs: it leaves pending in this transition, and no later frame of it is placed
    /// (`lean/Embedded/Cut.lean`, `Peers.read`).
    fn placed(&mut self, held: &mut Field, writer: Writer, admission: Admission) -> Out<()> {
        let places: BTreeMap<(u32, Writer), u64> = self
            .pending
            .iter()
            .filter(|(_, pending)| pending.writer == writer)
            .filter(|(dot, _)| matches!(dot.place, Place::Member(_)))
            .map(|(_, pending)| ((pending.author, pending.framed), pending.moved))
            .collect();
        let ready = match admission.next {
            Some(next) => admission
                .ready
                .zip(next.from.checked_sub(1))
                .map(|(ready, last)| ready.min(last)),
            None => admission.ready,
        };
        let through = if admission.sealed {
            Some(u64::MAX)
        } else {
            ready
        };
        for ((place, framed), moved) in places {
            if let Some(index) = admission.index {
                held.index(place, framed, index)?;
            }
            held.decide(
                place,
                framed,
                through.map(|through| through.saturating_add(moved)),
            )?;
        }
        if admission.sealed {
            let unrun: Vec<Dot> = self
                .pending
                .iter()
                .filter(|(dot, pending)| {
                    dot.owned().is_none()
                        && pending.writer == writer
                        && pending.folded.is_none()
                        && ready.is_none_or(|ready| pending.record > ready)
                })
                .map(|(dot, _)| *dot)
                .collect();
            for dot in unrun {
                self.pending.remove(&dot);
                held.forget(dot)?;
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Moved: `writer`'s answer names `next`, the writer its push 0
    /// took over `writer`'s push `next.from` for, so each placed record pending at or past it
    /// waits on `next` from then, at its push there.
    fn succeed(&mut self, writer: Writer, next: Next) {
        for (dot, pending) in &mut self.pending {
            if dot.owned().is_none()
                && pending.writer == writer
                && pending.folded.is_none()
                && pending.record >= next.from
            {
                pending.writer = next.writer;
                pending.record -= next.from;
                pending.moved += next.from;
            }
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: what a record of `held` keys against: the control
    /// version its head stands at, the row version the last applied chunk answer read and, while
    /// the head stands at no control, the digest of the value it was seeded from, which the push
    /// judges the field's first state by.
    fn pair(&self, held: &Field) -> Pair {
        let (control, row) = self
            .answered
            .map_or((None, None), |(control, page)| (control, page.row));
        Pair {
            control,
            row,
            seed: control.is_none().then(|| held.origin()).flatten(),
        }
    }
}

/// A minted record of a store that reopened, as its row keeps it.
#[derive(Clone, Debug)]
pub struct Resumed {
    pub name: String,
    pub counter: i64,
    pub writer: Option<Writer>,
    /// Whether its push was answered before the store closed.
    pub answered: bool,
    /// Whether that answer retracted it (docs/spec/fields/log.yaml, Prepared).
    pub retracted: bool,
}

/// What one held field asks the deployment for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    /// Its chunks, with the device's control version.
    pub chunks: Option<Option<Version>>,
    /// The writers whose status of the field it reads, each with the push of its own whose
    /// decision the read asks after: the least of a placed record's pending.
    pub status: BTreeMap<Writer, Option<u64>>,
}

/// Notes that the wants of `name` may have moved.
fn mark(dirty: &mut Option<BTreeSet<String>>, name: &str) {
    if let Some(dirty) = dirty
        && !dirty.contains(name)
    {
        dirty.insert(name.to_owned());
    }
}

/// The subscriptions the driver's state holds open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// Each field whose chunks it asks, with the device's control version.
    pub chunks: Vec<(String, Option<Version>)>,
    pub status: Vec<(Writer, String, Option<u64>)>,
    pub markers: Vec<Writer>,
}

/// Counted work the gates read.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub calls: u64,
    pub fenced: u64,
    pub kept: u64,
    pub runs: u64,
    pub records: u64,
    /// Held records a mint read to size its call.
    pub walked: u64,
    /// Chunk answers held back for a copy's rows (docs/spec/sync/reclaim.yaml, Wait).
    pub deferred: u64,
}

/// The records of the call on the wire, in its order, and how many leading it the commits
/// settling their pushes answered ([`Held::verdicts`]), which its answer ([`Held::answer`]) does
/// not answer again.
struct Flight {
    records: Vec<(u64, String, i64)>,
    verdicted: usize,
}

/// Verdicts a commit answered over the store's held fields ([`Held::verdicts`]): what they
/// settled, and the fields whose view a refusal moved, which that commit shows.
#[derive(Default)]
pub struct Verdicted {
    pub settled: Vec<Settled>,
    pub shown: BTreeSet<String>,
}

impl Verdicted {
    fn refused(&mut self, name: &str, refused: Option<Settled>) {
        if let Some(refused) = refused {
            self.shown.insert(name.to_owned());
            self.settled.push(refused);
        }
    }
}

pub struct Held {
    pub writer: Writer,
    retired: Vec<Writer>,
    fields: BTreeMap<String, Hold>,
    /// Every record not yet answered, in authoring order.
    order: BTreeMap<u64, (String, i64)>,
    next: u64,
    cost: BTreeMap<(String, i64), u64>,
    flight: Option<Flight>,
    /// The writer the call on the wire carries the records of: one writer's a call
    /// (docs/spec/sync/reclaim.yaml, Owners).
    flown: Writer,
    /// The parts of a closed call and the kept tails to send before anything new, each a count
    /// of the minted records leading `order` (C9, §1).
    parts: VecDeque<usize>,
    whole: bool,
    /// Markers whose revisions are kept, and those a returned fence made durable.
    revised: BTreeSet<u64>,
    durable: BTreeSet<u64>,
    seen: u64,
    /// The fields whose wants may have moved since [`Held::changed`] last answered; none when
    /// every field's may have.
    dirty: Option<BTreeSet<String>>,
    /// docs/spec/fields/sequencer.yaml, Lag: the fields whose wants [`Held::changed`] took since
    /// [`Held::lag_moved`] last answered, none when any may have moved; and the fields it counts
    /// lagging, each holding an own answered record no fold reached in a row the store holds.
    moved: Option<BTreeSet<String>>,
    lagged: BTreeSet<String>,
    /// docs/spec/fields/conflicts.yaml, Front: the fields an own frame's gate waits on, whose
    /// chunks stay asked for until they land.
    gated: BTreeSet<String>,
    /// Whether a record waited on its field's chunk answer since [`Held::waited`] last answered.
    waiting: bool,
    /// The last queued push, by its commit and id, whose held fields a stopped dispatch held.
    behind: Option<(i64, String)>,
    /// docs/spec/sync/reclaim.yaml, Wait: the writer of the store's queue's front and how many
    /// of its pushes the device holds answers for, which the driver states before each
    /// transition and answer; none where it states nothing, every answer landing as it names.
    pub heard: Option<(Writer, u64)>,
    /// docs/spec/sync/reclaim.yaml, Owners: the push through which a status read admitted each
    /// retired writer of the store's.
    admitted: BTreeMap<Writer, u64>,
    /// Each own record answered retracted, by its field, counter and its push's commit: it stays
    /// in its field's view until every held page has answered at or after that commit, when the
    /// rows its record wrote are released, so a row it wrote moves from its device's write to the
    /// deployment's answer whole (docs/spec/sync/pages.yaml, Applied).
    retracting: Vec<(String, i64, u64)>,
    pub lines: Lines,
    pub counts: Counts,
}

impl Held {
    #[must_use]
    pub fn new(writer: Writer) -> Self {
        Self {
            writer,
            retired: Vec::new(),
            fields: BTreeMap::new(),
            order: BTreeMap::new(),
            next: 0,
            cost: BTreeMap::new(),
            flight: None,
            flown: writer,
            parts: VecDeque::new(),
            whole: false,
            revised: BTreeSet::new(),
            durable: BTreeSet::new(),
            seen: 0,
            dirty: None,
            moved: None,
            lagged: BTreeSet::new(),
            gated: BTreeSet::new(),
            waiting: false,
            behind: None,
            heard: None,
            admitted: BTreeMap::new(),
            retracting: Vec::new(),
            lines: Lines::default(),
            counts: Counts::default(),
        }
    }

    /// The held state of a store that reopened under `writer`: of `minted`, the records a call
    /// minted (each goes again with the pair its row keeps, docs/spec/sync/push.yaml, Lost), each
    /// one whose push was answered before the store closed and which no fold has yet settled
    /// pending again under the writer it was minted under, a writer a rotation retired being
    /// retired again. Its push's commit precedes every transition of the reopened session, so each
    /// judges it, and one answered retracted leaves at the session's first release
    /// (docs/spec/fields/log.yaml, Prepared).
    #[must_use]
    pub fn resume(writer: Writer, minted: &[Resumed]) -> Self {
        let mut held = Self::new(writer);
        for record in minted {
            held.hold(&record.name);
            let under = record.writer.unwrap_or(writer);
            if under != writer && !held.retired.contains(&under) {
                held.retired.push(under);
            }
            if !record.answered {
                continue;
            }
            let Some(holding) = held.fields.get_mut(&record.name) else {
                continue;
            };
            holding.pending.insert(
                Dot::own(record.counter),
                Tracked {
                    retracted: record.retracted,
                    ..Tracked::own(under, 0, None)
                },
            );
            if record.retracted {
                held.retracting
                    .push((record.name.clone(), record.counter, 0));
            }
        }
        held
    }

    /// A field the device holds: its seed before any chunk answer, which keys nothing.
    pub fn hold(&mut self, name: &str) {
        if self.fields.contains_key(name) {
            return;
        }
        mark(&mut self.dirty, name);
        self.fields.insert(
            name.to_owned(),
            Hold {
                answered: None,
                page: None,
                paged: 0,
                refused: false,
                chunked: 0,
                landed: None,
                pending: BTreeMap::new(),
                ask: false,
                row: None,
                deferred: None,
                statused: Vec::new(),
                flips: BTreeMap::new(),
                naming: BTreeSet::new(),
                rooms: Roomed::default(),
                fresh: 0,
            },
        );
    }

    /// docs/spec/fields/conflicts.yaml, Front: the fields `names` the gate of the store's first
    /// waiting frame waits on, each held and its chunks asked for until they land; a field no
    /// longer named goes back to its own wants.
    pub fn gate(&mut self, names: Vec<String>) {
        let names: BTreeSet<String> = names.into_iter().collect();
        if names == self.gated {
            return;
        }
        for name in self.gated.symmetric_difference(&names) {
            mark(&mut self.dirty, name);
        }
        for name in &names {
            self.hold(name);
        }
        self.gated = names;
    }

    /// Whether the driver holds the field.
    #[must_use]
    pub fn holds(&self, name: &str) -> bool {
        self.fields.contains_key(name)
    }

    /// Whether the field's chunks are the page's.
    #[must_use]
    pub fn current(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(Self::agrees)
    }

    fn agrees(holding: &Hold) -> bool {
        match (holding.answered, holding.page) {
            (Some((_, answered)), Some(page)) => answered == page,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }

    /// docs/spec/fields/log.yaml, Unlanded: whether a record of the field is keyed against a
    /// state the deployment holds, so it may go: once a chunk answer landed on the state its
    /// records are keyed against (build5.md §2.3). A seed the device made of the row stands on
    /// an answer that the field is unstarted while the page agrees with it or the answer landed
    /// after the page last moved, the deployment's first state being the seed of that value
    /// (merge.yaml, Born); a started field's answer keys its records again as it lands ([`land`]),
    /// and one that landed before the seed is asked for again from no version. The field is held,
    /// so its chunks are asked for while the record waits, and that answer's landing, or the
    /// read's refusal, ends the wait: a refused read sends the record as it stands, for the
    /// deployment to judge. So does a record of `push` at or below the admission of the answer
    /// the field holds back (docs/spec/sync/reclaim.yaml, Wait): the deployment answers that push
    /// from its receipt or refuses it `reclaimed`, never running its rows, and while an answer
    /// waits the queue's first push is at or below it, so the queue never waits on its landing.
    /// A record of a row its call inserts before it (`born`) waits for no answer while the field
    /// holds none: no transaction reads that row before the call commits, so the field's first
    /// state is the seed of the value the insert stored (`lean/Embedded/Burst.lean`,
    /// `born_applied`).
    pub fn keys(
        &mut self,
        fields: &mut Fields,
        name: &str,
        push: Option<u64>,
        born: bool,
    ) -> Out<bool> {
        self.hold(name);
        let held = field(fields, name)?;
        let holding = self
            .fields
            .get_mut(name)
            .ok_or_else(|| broken("a held field"))?;
        let decided = holding
            .deferred
            .as_ref()
            .is_some_and(|(chunks, _)| match self.heard {
                Some((front, _)) if front != self.writer => true,
                _ => matches!(chunks, Chunks::Started { writer, admitted: Some(admitted), .. }
                if *writer == self.writer
                    && self.heard.is_some_and(|(current, _)| current == *writer)
                    && push.is_some_and(|push| push <= admitted.ready)),
            });
        let keyed = match holding.answered {
            _ if holding.refused || decided => true,
            None if born => true,
            Some(_) if !held.seeded() => true,
            Some((None, page)) if Self::agrees(holding) || holding.chunked > holding.paged => {
                if held.origin() == Some(page.digest) {
                    held.stand();
                }
                true
            }
            Some((Some(_), _)) => {
                holding.answered = None;
                mark(&mut self.dirty, name);
                false
            }
            None | Some((None, _)) => false,
        };
        self.waiting |= !keyed;
        Ok(keyed)
    }

    /// docs/spec/fields/log.yaml, Unlanded: the last queued push whose held fields are held.
    #[must_use]
    pub const fn behind(&self) -> Option<&(i64, String)> {
        self.behind.as_ref()
    }

    /// The queued pushes through `push` had their held fields held.
    pub fn walked(&mut self, push: (i64, String)) {
        self.behind = Some(push);
    }

    /// docs/spec/storage/ids.md, Settled: each held field the store refiled under its row's
    /// hosted id, `(minted, hosted)`, held under the hosted name with its records, every read of
    /// the minted name asked again under it.
    pub fn renamed(&mut self, renamed: Vec<(String, String)>) {
        for (from, to) in renamed {
            mark(&mut self.dirty, &from);
            mark(&mut self.dirty, &to);
            if let Some(holding) = self.fields.remove(&from) {
                match self.fields.get_mut(&to) {
                    Some(into) => into.pending.extend(holding.pending),
                    None => {
                        self.fields.insert(to.clone(), holding);
                    }
                }
            }
            for (name, _) in self.order.values_mut() {
                if *name == from {
                    to.clone_into(name);
                }
            }
            for (_, name, _) in self
                .flight
                .iter_mut()
                .flat_map(|flight| &mut flight.records)
            {
                if *name == from {
                    to.clone_into(name);
                }
            }
            let costs: Vec<_> = self
                .cost
                .range((from.clone(), i64::MIN)..=(from.clone(), i64::MAX))
                .map(|((_, counter), micros)| (*counter, *micros))
                .collect();
            for (counter, micros) in costs {
                self.cost.remove(&(from.clone(), counter));
                self.cost.insert((to.clone(), counter), micros);
            }
            if self.lagged.remove(&from) {
                self.lagged.insert(to.clone());
            }
            for (name, _, _) in &mut self.retracting {
                if *name == from {
                    to.clone_into(name);
                }
            }
            if self.gated.remove(&from) {
                self.gated.insert(to);
            }
        }
    }

    /// Whether a record waited on its field's chunk answer since this last answered.
    pub fn waited(&mut self) -> bool {
        std::mem::take(&mut self.waiting)
    }

    /// A local commit of `name`'s record `counter`, predicted to cost `micros` of user time.
    pub fn author(&mut self, name: &str, counter: i64, micros: u64) {
        self.next += 1;
        self.order.insert(self.next, (name.to_owned(), counter));
        self.cost.insert((name.to_owned(), counter), micros);
    }

    /// The fields the call on the wire carries records of.
    #[must_use]
    pub fn flying(&self) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .flight
            .iter()
            .flat_map(|flight| &flight.records)
            .map(|(_, name, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// The fields holding a chunk answer back (docs/spec/sync/reclaim.yaml, Wait).
    #[must_use]
    pub fn deferring(&self) -> Vec<String> {
        self.fields
            .iter()
            .filter(|(_, holding)| holding.deferred.is_some())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// docs/spec/sync/reclaim.yaml, Wait: a push carrying no held record was answered, or the
    /// store rotated, as `heard` states; each answer held back whose wait that ended lands.
    pub fn hear(&mut self, fields: &mut Fields, heard: Option<(Writer, u64)>) -> Out<Vec<Settled>> {
        self.heard = heard;
        self.release(fields)
    }

    /// docs/spec/sync/reset.md, Denied: the store's answered records a reset cleared untold, each
    /// by its field's name, counter and the writer it was pushed under, the current one or one a
    /// fresh writer at an open retired (a record holding another writer's is not it), refused with its code before the store empties, so the
    /// keep carries each as a `rejected` revision; a field or record held here no more names
    /// nothing.
    pub fn denied(
        &mut self,
        fields: &mut Fields,
        denied: &[(String, i64, Code, Writer)],
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        for (name, counter, code, writer) in denied {
            let Some(record) = fields.get(name).and_then(|held| held.record(*counter)) else {
                continue;
            };
            if record.writer.is_some_and(|pushed| pushed != *writer) {
                continue;
            }
            mark(&mut self.dirty, name);
            if let Some(holding) = self.fields.get_mut(name) {
                holding.pending.remove(&Dot::own(*counter));
            }
            settled.extend(refused(fields, name, *counter, *code)?);
        }
        Ok(settled)
    }

    /// The held fields of the store a transition may move here: those it answers, and every field
    /// holding a chunk answer back, which its release may land.
    #[must_use]
    pub fn moving(&self, transition: &Transition) -> Vec<String> {
        let mut names = Self::touched(transition);
        names.extend(self.deferring());
        names.sort_unstable();
        names.dedup();
        names
    }

    /// The fields a transition may move: those it answers.
    #[must_use]
    pub fn touched(transition: &Transition) -> Vec<String> {
        let mut names: BTreeSet<&String> = BTreeSet::new();
        names.extend(transition.chunks.iter().map(|(name, _)| name));
        names.extend(transition.markers.iter().map(|marker| &marker.field));
        names.extend(transition.status.iter().map(|(_, name, _, _)| name));
        names.extend(transition.pages.iter().map(|(name, _)| name));
        names.extend(transition.current.iter());
        names.extend(transition.refused.iter());
        names.into_iter().cloned().collect()
    }

    /// Whether the field holds a record another member's frame placed, which a transition whose
    /// chunk answer is still valid may release.
    #[must_use]
    pub fn placing(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            holding
                .pending
                .keys()
                .next_back()
                .is_some_and(|dot| dot.owned().is_none())
                || holding.rooms.telling()
        })
    }

    /// docs/spec/sync/peers.yaml, Released: the records placement filed, each pending until its
    /// author's push is decided, under the writer its frame named.
    pub fn placed(&mut self, held: Vec<storage::PlacedHeld>) {
        for placed in held {
            self.hold(&placed.field);
            mark(&mut self.dirty, &placed.field);
            let moved = placed.frame.saturating_sub(placed.record.saturating_add(1));
            if placed.author == storage::held::ROOMED {
                if let Some(holding) = self.fields.get_mut(&placed.field) {
                    holding.rooms.place(placed.dot, placed.writer);
                }
                continue;
            }
            if let Some(holding) = self.fields.get_mut(&placed.field) {
                holding.pending.entry(placed.dot).or_insert(Tracked {
                    author: placed.author,
                    writer: placed.writer,
                    framed: placed.writer,
                    ts: None,
                    folded: None,
                    record: placed.record,
                    moved,
                    retracted: false,
                });
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room records their rooms decided since, told at the
    /// commit `ts`: one a landing's marks decided, or a switch held out, leaves once the field's
    /// chunks read at or past `ts` land; one taken back left its field already.
    pub fn left(&mut self, left: Vec<storage::LeftHeld>, ts: u64) {
        for left in left {
            let Some(holding) = self.fields.get_mut(&left.field) else {
                continue;
            };
            mark(&mut self.dirty, &left.field);
            if left.landed {
                holding.rooms.tell(left.dot, ts);
            } else {
                holding.rooms.take(left.dot);
            }
        }
    }

    /// Every field this writer holds.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.fields.keys().cloned().collect()
    }

    /// The markers whose revisions are kept: at most what a call's `forget` names.
    #[must_use]
    pub fn revised(&self) -> Vec<u64> {
        self.revised.iter().copied().collect()
    }

    #[must_use]
    pub const fn busy(&self) -> bool {
        self.flight.is_some()
    }

    /// The fields holding a record answered retracted whose commit the release through `through`
    /// releases the rows of.
    #[must_use]
    pub fn retracted(&self, through: u64) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .retracting
            .iter()
            .filter(|(_, _, ts)| *ts <= through)
            .map(|(name, _, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// Takes each record answered retracted whose commit the release through `through` releases
    /// the rows of out of its field's view, in that release's turn; a field the store holds no
    /// more has no view to leave. A bare field it leaves holding no record takes the row's value
    /// as its head in that turn ([`rebirth`]), for no transition need touch the field again
    /// (docs/spec/fields/log.yaml, Unlanded).
    pub fn retract(&mut self, fields: &mut Fields, through: u64) -> Out<()> {
        let (due, kept) = std::mem::take(&mut self.retracting)
            .into_iter()
            .partition(|(_, _, ts)| *ts <= through);
        self.retracting = kept;
        let mut by: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (name, counter, _) in due {
            by.entry(name).or_default().push(counter);
        }
        for (name, counters) in by {
            if let Some(holding) = self.fields.get_mut(&name) {
                for counter in &counters {
                    holding.pending.remove(&Dot::own(*counter));
                }
            }
            if let Some(held) = fields.get_mut(&name) {
                held.refuse(&counters)?;
                if let Some(holding) = self.fields.get_mut(&name) {
                    rebirth(holding, held, &name)?;
                }
            }
            mark(&mut self.dirty, &name);
        }
        Ok(())
    }

    /// Records not yet answered, and records answered but not yet folded or retracted.
    #[must_use]
    pub fn unsettled(&self) -> usize {
        self.order.len()
            + self
                .fields
                .values()
                .map(|holding| holding.pending.len())
                .sum::<usize>()
    }

    /// The call to send now, if any: none while one is on the wire (Serial).
    pub fn send(&mut self, fields: &mut Fields) -> Out<Option<Call>> {
        if self.flight.is_some() {
            return Ok(None);
        }
        if let Some(&part) = self.parts.front() {
            let chosen: Vec<(u64, String, i64)> = self
                .order
                .iter()
                .take(part)
                .map(|(seq, (name, counter))| (*seq, name.clone(), *counter))
                .collect();
            if !chosen.is_empty() {
                return self.carry(fields, chosen, false).map(Some);
            }
            self.parts.clear();
        }
        let (run, call) = (self.lines.run, self.lines.call);
        let most_runs = (self.lines.contexts.saturating_sub(self.lines.held_back)
            / self.lines.per_run.max(1)) as usize;
        let named: BTreeSet<String> = self.order.values().map(|(name, _)| name.clone()).collect();
        let mut keyed = BTreeSet::new();
        for name in named {
            if self.keys(fields, &name, None, false)? {
                keyed.insert(name);
            }
        }
        let mut chosen: Vec<(u64, String, i64)> = Vec::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let (mut runs, mut in_run, mut total) = (1usize, 0u64, 0u64);
        let mut batch: Option<Writer> = None;
        let mut unnamed = None;
        for (seq, (name, counter)) in &self.order {
            if !keyed.contains(name) {
                break;
            }
            let writer = self.writer_of(fields, name, *counter)?;
            if batch.is_some_and(|batch| batch != writer) {
                break;
            }
            if !self.goes(fields, name, writer)? {
                unnamed = Some(name.clone());
                break;
            }
            batch = Some(writer);
            let micros = self
                .cost
                .get(&(name.clone(), *counter))
                .copied()
                .unwrap_or(0);
            if !chosen.is_empty() && micros > run {
                break;
            }
            if !chosen.is_empty() && in_run + micros > run {
                if runs == most_runs || total + micros > call {
                    break;
                }
                runs += 1;
                in_run = 0;
            }
            if !chosen.is_empty() && total + micros > call {
                break;
            }
            in_run += micros;
            total += micros;
            *counts.entry(name.clone()).or_default() += 1;
            chosen.push((*seq, name.clone(), *counter));
        }
        if let Some(name) = &unnamed {
            self.name(fields, name)?;
            self.waiting = true;
        }
        let mut fence = false;
        let writer = batch.unwrap_or(self.writer);
        for (name, count) in &counts {
            let held = field(fields, name)?;
            let pair = self
                .fields
                .get(name)
                .ok_or_else(|| broken("field"))?
                .pair(held);
            let minted = held.mint(*count, writer, pair)?;
            fence |= !minted.is_empty();
        }
        chosen.truncate(fit(fields, &counts, &chosen)?);
        if chosen.is_empty() {
            return Ok(None);
        }
        self.carry(fields, chosen, fence).map(Some)
    }

    /// The row of `name`'s record `counter`, minted now with every unsent record of the field
    /// before it under this writer, the pair it keyed against, and whether this mint fences the
    /// call. The product's push lane sizes its calls by Convex's argument bound and its records
    /// bound and halves on a failure (docs/spec/sync/push.yaml, Untyped), so it mints a record's
    /// held rows as it chooses the record, and [`Self::fly`] puts them on the wire. `cursor` is
    /// the field's last mint of the call being sized, its counter and how many unsent records it
    /// minted through: a call takes the unsent records in counter order, so the next is the one
    /// after.
    pub fn minted(
        &mut self,
        fields: &mut Fields,
        name: &str,
        counter: i64,
        cursor: &mut Option<(i64, usize)>,
    ) -> Out<(Vec<Edited>, Pair, u64, bool)> {
        self.hold(name);
        let held = field(fields, name)?;
        let limit = if let Some((_, limit)) = cursor.filter(|(last, _)| *last < counter) {
            limit + 1
        } else {
            let mut walked = 0;
            let limit = held
                .recorded()
                .inspect(|_| walked += 1)
                .filter(|record| record.stage.phase() != Phase::Sent)
                .take_while(|record| record.counter <= counter)
                .count();
            self.counts.walked += walked;
            limit
        };
        *cursor = Some((counter, limit));
        let writer = held.writer_of(counter).unwrap_or(self.writer);
        let pair = self.holding(name)?.pair(held);
        let minted = held.mint(limit, writer, pair)?;
        let (pair, stamp) = held
            .record(counter)
            .map(|record| (record.pair, record.stamp))
            .ok_or_else(|| broken("a held record a push names"))?;
        let rows = held
            .rows(counter)
            .ok_or_else(|| broken("a held record a push names"))?;
        Ok((rows, pair, stamp, !minted.is_empty()))
    }

    /// The push lane's call goes on the wire carrying `entries`, the held records its records
    /// name, in the call's order, minted by [`Self::minted`].
    pub fn fly(
        &mut self,
        fields: &mut Fields,
        entries: &[(String, i64)],
        fence: bool,
    ) -> Out<Call> {
        if self.flight.is_some() {
            return Err(broken("a second call on the wire"));
        }
        let chosen = entries
            .iter()
            .map(|(name, counter)| (0, name.clone(), *counter))
            .collect();
        self.carry(fields, chosen, fence)
    }

    /// The writer `name`'s own record `counter` was written under, whose call carries it.
    fn writer_of(&self, fields: &mut Fields, name: &str, counter: i64) -> Out<Writer> {
        Ok(field(fields, name)?
            .writer_of(counter)
            .unwrap_or(self.writer))
    }

    /// Whether a record of `writer` in `name` may go, in its own call: once the field holds no
    /// items of a writer it succeeded under an index no dictionary gave, for a writer waits on
    /// nothing else of its own index as any first write does (docs/spec/sync/reclaim.yaml,
    /// Owners).
    pub fn goes(&self, fields: &mut Fields, name: &str, writer: Writer) -> Out<bool> {
        Ok(!field(fields, name)?.unnamed(writer))
    }

    /// docs/spec/sync/reclaim.yaml, Owners: whether the record `counter` of `name` may go
    /// ([`Self::goes`]); one that may not waits on the retired writers no dictionary named.
    pub fn named(&mut self, fields: &mut Fields, name: &str, counter: i64) -> Out<bool> {
        let writer = self.writer_of(fields, name, counter)?;
        if self.goes(fields, name, writer)? {
            return Ok(true);
        }
        self.name(fields, name)?;
        self.waiting = true;
        Ok(false)
    }

    /// docs/spec/sync/reclaim.yaml, Owners: whether a record of `name` waits on a retired
    /// writer's status read for its index.
    #[must_use]
    pub fn naming(&self, name: &str) -> bool {
        self.fields
            .get(name)
            .is_some_and(|holding| !holding.naming.is_empty())
    }

    /// docs/spec/sync/reclaim.yaml, Owners: a record of `name` waits on the retired writers no
    /// dictionary named, whose status is read for their index.
    fn name(&mut self, fields: &mut Fields, name: &str) -> Out<()> {
        let unnamed: BTreeSet<Writer> = field(fields, name)?.owners().unnamed_writers().collect();
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(());
        };
        if holding.naming != unnamed {
            holding.naming = unnamed;
            mark(&mut self.dirty, name);
        }
        Ok(())
    }

    /// A status read admitted `writer` through `admission.ready`: kept where it is a retired
    /// writer of the store's, whose admitted records a chunk answer may hold rows of while the
    /// field holds them unanswered (docs/spec/sync/reclaim.yaml, Owners).
    fn admit(&mut self, fields: &Fields, name: &str, writer: Writer, admission: Admission) {
        let (Some(ready), Some(held)) = (admission.ready, fields.get(name)) else {
            return;
        };
        if held
            .owners()
            .retired
            .iter()
            .any(|retired| retired.writer == writer)
        {
            let admitted = self.admitted.entry(writer).or_default();
            *admitted = (*admitted).max(ready);
        }
    }

    /// The statuses `chunks` carries of the field's members, each admission kept as
    /// [`Self::admit`] keeps it.
    fn admit_members(&mut self, fields: &Fields, name: &str, chunks: &Chunks) {
        let (Chunks::Started { members, .. }, Some(held)) = (chunks, fields.get(name)) else {
            return;
        };
        for named in members {
            let retired = held
                .owners()
                .retired
                .iter()
                .find(|retired| Hex::encode(&retired.writer.0) == named.writer);
            if let (Some(retired), Some(ready)) = (retired, named.admission.ready) {
                let admitted = self.admitted.entry(retired.writer).or_default();
                *admitted = (*admitted).max(ready);
            }
        }
    }

    /// Runs of a call's records at the user Line.
    fn runs(&self, call: &Call) -> Vec<usize> {
        let line = self.lines.run;
        let mut runs = Vec::new();
        let (mut count, mut micros) = (0usize, 0u64);
        for (name, counter, _) in &call.records {
            let cost = self
                .cost
                .get(&(name.clone(), *counter))
                .copied()
                .unwrap_or(0);
            if count > 0 && micros + cost > line {
                runs.push(count);
                count = 0;
                micros = 0;
            }
            count += 1;
            micros += cost;
        }
        if count > 0 {
            runs.push(count);
        }
        runs
    }

    /// Puts `chosen` on the wire: their rows as minted, in order.
    fn carry(
        &mut self,
        fields: &mut Fields,
        chosen: Vec<(u64, String, i64)>,
        fence: bool,
    ) -> Out<Call> {
        let mut by_field: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (_, name, counter) in &chosen {
            by_field.entry(name.clone()).or_default().insert(*counter);
        }
        let mut rows: BTreeMap<(String, i64), Vec<Edited>> = BTreeMap::new();
        let mut pairs = Vec::new();
        let writer = match chosen.first() {
            Some((_, name, counter)) => self.writer_of(fields, name, *counter)?,
            None => self.writer,
        };
        for (name, counters) in &by_field {
            let holding = self.fields.get(name).ok_or_else(|| broken("field"))?;
            let held = field(fields, name)?;
            for (counter, row) in send_some(held, counters) {
                rows.insert((name.clone(), counter), row);
            }
            let pair = counters
                .iter()
                .next_back()
                .and_then(|last| held.record(*last))
                .map_or_else(|| holding.pair(held), |record| record.pair);
            pairs.push((name.clone(), pair));
        }
        let mut records = Vec::new();
        for (_, name, counter) in &chosen {
            let row = rows
                .remove(&(name.clone(), *counter))
                .ok_or_else(|| broken("a chosen record not minted"))?;
            records.push((name.clone(), *counter, row));
        }
        if fence {
            self.durable.clone_from(&self.revised);
        }
        let forget: Vec<u64> = self.durable.iter().copied().collect();
        self.counts.calls += 1;
        self.counts.fenced += u64::from(fence);
        self.counts.records += records.len() as u64;
        let whole = std::mem::take(&mut self.whole);
        let mut members = BTreeSet::new();
        for holding in self.fields.values() {
            for (dot, pending) in &holding.pending {
                if matches!(dot.place, Place::Member(_)) && pending.folded.is_none() {
                    members.insert(pending.writer);
                }
            }
        }
        self.flight = Some(Flight {
            records: chosen,
            verdicted: 0,
        });
        self.flown = writer;
        let mut call = Call {
            writer,
            records,
            pairs,
            runs: Vec::new(),
            forget,
            fence,
            whole,
            members: members.into_iter().collect(),
        };
        call.runs = self.runs(&call);
        self.counts.runs += call.runs.len() as u64;
        Ok(call)
    }

    /// The held fields the verdicts of the next `records` records of the call on the wire move:
    /// those the commit settling their push answers ([`Self::verdicts`]).
    #[must_use]
    pub fn answering(&self, records: usize) -> Vec<String> {
        let names: BTreeSet<&String> = self
            .unverdicted()
            .take(records)
            .map(|(_, name, _)| name)
            .collect();
        names.into_iter().cloned().collect()
    }

    /// The records of the call on the wire no verdict answered yet, in its order.
    fn unverdicted(&self) -> impl Iterator<Item = &(u64, String, i64)> {
        self.flight
            .iter()
            .flat_map(|flight| flight.records.iter().skip(flight.verdicted))
    }

    /// The verdicts of the next records of the call on the wire, in its order, answered at its
    /// commit `ts` over the store's held `fields` in the commit that settles their push, so a
    /// store that reopens holds each verdict's answer exactly when it no longer queues the push
    /// (docs/spec/fields/log.yaml, Prepared).
    pub fn verdicts(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        verdicts: Vec<Verdict>,
    ) -> Out<Verdicted> {
        let records: Vec<(u64, String, i64)> =
            self.unverdicted().take(verdicts.len()).cloned().collect();
        if records.len() != verdicts.len() {
            return Err(broken("a verdict a record"));
        }
        let mut verdicted = Verdicted::default();
        let mut leaving: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (record, verdict) in records.iter().zip(verdicts) {
            self.verdict(fields, ts, record, verdict, &mut verdicted, &mut leaving)?;
        }
        for (name, counters) in leaving {
            field(fields, &name)?.refuse(&counters)?;
        }
        if let Some(flight) = &mut self.flight {
            flight.verdicted += records.len();
        }
        Ok(verdicted)
    }

    /// The verdict of the flown record `(seq, name, counter)`, answered at `ts`.
    fn verdict(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        (seq, name, counter): &(u64, String, i64),
        verdict: Verdict,
        verdicted: &mut Verdicted,
        leaving: &mut BTreeMap<String, Vec<i64>>,
    ) -> Out<()> {
        let writer = self.flown;
        match verdict {
            Verdict::NotRun => field(fields, name)?.keep(*counter),
            verdict @ (Verdict::Applied | Verdict::Replaced) => {
                self.order.remove(seq);
                if let Some(code) = self.flip(name, *counter) {
                    Self::refuse(fields, verdicted, leaving, (name, *counter), code)?;
                    return Ok(());
                }
                if verdict == Verdict::Replaced {
                    verdicted.settled.extend(replaced(fields, name, *counter)?);
                }
                field(fields, name)?.answered(*counter);
                let holding = self.holding(name)?;
                let landed = holding.landed.is_some_and(|(asked, landed, status)| {
                    asked == writer && ts <= landed && folds(status.as_ref(), *counter)
                });
                let folded = landed.then_some(holding.chunked);
                holding
                    .pending
                    .insert(Dot::own(*counter), Tracked::own(writer, ts, folded));
            }
            Verdict::Retracted => {
                self.order.remove(seq);
                self.flip(name, *counter);
                field(fields, name)?.retracted(*counter);
                self.holding(name)?.pending.insert(
                    Dot::own(*counter),
                    Tracked {
                        retracted: true,
                        ..Tracked::own(writer, ts, None)
                    },
                );
                self.retracting.push((name.clone(), *counter, ts));
            }
            Verdict::Refused(code) => {
                self.order.remove(seq);
                self.flip(name, *counter);
                Self::refuse(fields, verdicted, leaving, (name, *counter), code)?;
                if code == Code::Rejected {
                    self.holding(name)?.ask = true;
                }
            }
        }
        Ok(())
    }

    /// The record `(name, counter)` of a call's verdicts refused with `code`: settled now, and it
    /// leaves its field with the call's other refusals of it.
    fn refuse(
        fields: &mut Fields,
        verdicted: &mut Verdicted,
        leaving: &mut BTreeMap<String, Vec<i64>>,
        (name, counter): (&str, i64),
        code: Code,
    ) -> Out<()> {
        let settled = refusal(fields, name, counter, code)?;
        if settled.is_some() {
            leaving.entry(name.to_owned()).or_default().push(counter);
        }
        verdicted.refused(name, settled);
        Ok(())
    }

    /// The deployment answered the call on the wire: of its records, those whose verdicts the
    /// commits settling their pushes took ([`Self::verdicts`]) are answered already. A pending
    /// record a verdict found folded leaves with the answer, whatever it is.
    pub fn answer(&mut self, fields: &mut Fields, answer: Answer) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        let answer = match answer {
            Answer::Ran {
                ts,
                verdicts,
                chunks,
            } if self.flight.is_some() => {
                if verdicts.len() != self.unverdicted().count() {
                    return Err(broken("a verdict a record"));
                }
                settled.extend(self.verdicts(fields, ts, verdicts)?.settled);
                Answer::Ran {
                    ts,
                    verdicts: Vec::new(),
                    chunks,
                }
            }
            answer => answer,
        };
        let Flight {
            records: flight,
            verdicted,
        } = self
            .flight
            .take()
            .ok_or_else(|| broken("an answer with no call"))?;
        let part = self.parts.pop_front();
        let mut done: BTreeSet<String> = flight
            .iter()
            .take(verdicted)
            .map(|(_, name, _)| name.clone())
            .collect();
        match answer {
            Answer::Unread => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.keep(*counter);
                }
                self.whole = true;
                self.parts.push_front(part.unwrap_or(flight.len()));
            }
            kept @ (Answer::Kept | Answer::Reclaimed) => {
                for (_, name, counter) in flight.iter().skip(verdicted) {
                    field(fields, name)?.keep(*counter);
                }
                if let (Answer::Reclaimed, Some(part)) = (kept, part) {
                    self.parts.push_front(part);
                }
            }
            Answer::Ran { ts, chunks, .. } => {
                settled.extend(self.answered(fields, ts, chunks, &mut done)?);
                let tail = flight
                    .iter()
                    .filter(|(seq, _, _)| self.order.contains_key(seq))
                    .count();
                if tail > 0 {
                    self.counts.kept += tail as u64;
                    self.parts.push_front(tail);
                }
            }
        }
        for name in done {
            if let (Some(holding), Some(held)) = (self.fields.get_mut(&name), fields.get_mut(&name))
            {
                mark(&mut self.dirty, &name);
                settled.extend(forget_folded(&name, holding, held)?);
            }
        }
        settled.extend(self.release(fields)?);
        Ok(settled)
    }

    /// docs/spec/sync/reclaim.yaml, Wait: how `chunks`, an answer of the field `name` the device
    /// holds as `held`, lands. An answer of the current writer admitted past the newest push the
    /// device holds an answer for can hold a copy's rows under that writer, whose ids its own
    /// records' would take: it waits while the field holds a record not yet answered, whose answer
    /// tells them apart, and lands as any writer's otherwise. Once the store rotated past the
    /// writer, none of its records is unanswered, and the answer lands as the device's own.
    fn admits(&self, name: &str, chunks: &Chunks, held: &Field) -> Admits {
        if let Chunks::Started { .. } = chunks {
            if self.retired_waits(name, held) {
                return Admits::Wait;
            }
            if self.heard.is_some_and(|(front, _)| front != self.writer) {
                return Admits::Own;
            }
        }
        let Chunks::Started {
            writer,
            admitted: Some(admitted),
            ..
        } = chunks
        else {
            return Admits::Own;
        };
        let Some((current, heard)) = self.heard else {
            return Admits::Own;
        };
        if *writer != self.writer || *writer != current || admitted.ready < heard {
            return Admits::Own;
        }
        let answered = self.fields.get(name).map(|holding| &holding.pending);
        let unanswered = held.recorded().any(|record| {
            answered.is_none_or(|answered| !answered.contains_key(&Dot::own(record.counter)))
        });
        if unanswered {
            Admits::Wait
        } else {
            Admits::Any
        }
    }

    /// docs/spec/sync/reclaim.yaml, Owners: whether the field holds a record of a writer its store
    /// retired that a status read showed admitted while its answer has not landed: a chunk answer
    /// holds its row, beside the record, until that answer lands.
    fn retired_waits(&self, name: &str, held: &Field) -> bool {
        let answered = self.fields.get(name).map(|holding| &holding.pending);
        held.recorded().any(|record| {
            held.writer_of(record.counter)
                .filter(|writer| *writer != self.writer)
                .and_then(|writer| self.admitted.get(&writer))
                .is_some_and(|ready| {
                    u64::try_from(record.counter).is_ok_and(|counter| counter <= *ready)
                })
                && answered.is_none_or(|answered| !answered.contains_key(&Dot::own(record.counter)))
        })
    }

    /// Lands `chunks`, the answer of `name` read at `ts`, at the transition `at`, or holds it back
    /// while it waits (docs/spec/sync/reclaim.yaml, Wait).
    fn arrive(
        &mut self,
        fields: &mut Fields,
        (name, chunks): (&str, Chunks),
        (ts, at): (u64, u64),
    ) -> Out<Vec<Settled>> {
        self.admit_members(fields, name, &chunks);
        let admits = self.admits(name, &chunks, field(fields, name)?);
        let current = (admits == Admits::Own).then_some(self.writer);
        let Some(holding) = self.fields.get_mut(name) else {
            return Ok(Vec::new());
        };
        if admits == Admits::Wait {
            self.counts.deferred += 1;
            holding.deferred = Some((chunks, ts));
            return Ok(Vec::new());
        }
        holding.deferred.take_if(|(_, read)| *read <= ts);
        statused(holding, field(fields, name)?, (at, ts))?;
        let unkeyed = landing(holding, field(fields, name)?, chunks, current, (ts, at))?;
        Ok(self.unkeyed(name, unkeyed))
    }

    /// docs/spec/sync/reclaim.yaml, Wait: each answer held back lands once its wait ended, its
    /// field's records answered, the device holding an answer through its admission, or its
    /// writer retired; one still waiting is held again.
    fn release(&mut self, fields: &mut Fields) -> Out<Vec<Settled>> {
        let deferred: Vec<String> = self
            .fields
            .iter()
            .filter(|(_, holding)| holding.deferred.is_some())
            .map(|(name, _)| name.clone())
            .collect();
        let mut settled = Vec::new();
        if deferred.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for name in deferred {
            let Some((chunks, ts)) = self
                .fields
                .get_mut(&name)
                .and_then(|holding| holding.deferred.take())
            else {
                continue;
            };
            mark(&mut self.dirty, &name);
            settled.extend(self.arrive(fields, (&name, chunks), (ts, at))?);
            let Some(holding) = self.fields.get_mut(&name) else {
                continue;
            };
            if holding.deferred.is_none() {
                rebirth(holding, field(fields, &name)?, &name)?;
                settled.extend(forget_folded(&name, holding, field(fields, &name)?)?);
            }
        }
        Ok(settled)
    }

    /// Lands the unstarted answers a push gave at its commit `ts` for the fields it held bare, as
    /// one transition, naming in `done` each field whose pending records it may have folded.
    fn answered(
        &mut self,
        fields: &mut Fields,
        ts: u64,
        chunks: Vec<(String, Chunks)>,
        done: &mut BTreeSet<String>,
    ) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        if chunks.is_empty() {
            return Ok(settled);
        }
        self.seen += 1;
        let at = self.seen;
        for (name, chunks) in chunks {
            mark(&mut self.dirty, &name);
            if let (Chunks::Unstarted { page, own }, Some(holding)) =
                (&chunks, self.fields.get_mut(&name))
            {
                let (folded, unkeyed) = bare(
                    holding,
                    field(fields, &name)?,
                    &name,
                    (self.flown, ts),
                    (page.digest, *own),
                )?;
                settled.extend(folded);
                settled.extend(self.unkeyed(&name, unkeyed));
            }
            if let Some(holding) = self.fields.get_mut(&name) {
                statused(holding, field(fields, &name)?, (at, ts))?;
                let unkeyed = landing(
                    holding,
                    field(fields, &name)?,
                    chunks,
                    Some(self.flown),
                    (ts, at),
                )?;
                holding.deferred.take_if(|(_, read)| *read <= ts);
                settled.extend(self.unkeyed(&name, unkeyed));
            }
            if let Some(holding) = self.fields.get_mut(&name) {
                rebirth(holding, field(fields, &name)?, &name)?;
                done.insert(name);
            }
        }
        Ok(settled)
    }

    /// docs/spec/fields/log.yaml, Unlanded: the records of `name` its re-key refused leave the
    /// order unsent, each refused with its code.
    fn unkeyed(&mut self, name: &str, unkeyed: Vec<Unkeyed>) -> Vec<Settled> {
        if unkeyed.is_empty() {
            return Vec::new();
        }
        let counters: BTreeSet<i64> = unkeyed.iter().map(|record| record.counter).collect();
        self.unsent(name, &counters);
        unkeyed
            .into_iter()
            .map(|record| Settled::Refused {
                field: name.to_owned(),
                counter: record.counter,
                code: Code::refusing(&record.refusal),
                shown: record.shown,
                mutation: record.mutation,
            })
            .collect()
    }

    /// The records `counters` of `name` leave the order unsent.
    fn unsent(&mut self, name: &str, counters: &BTreeSet<i64>) {
        for counter in counters {
            self.flip(name, *counter);
        }
        self.order
            .retain(|_, (field, counter)| field != name || !counters.contains(counter));
        self.cost
            .retain(|(field, counter), _| field != name || !counters.contains(counter));
    }

    /// docs/spec/fields/merge.yaml, Assigned: the unsent records a settlement's respelling
    /// refused, each by its field's reference and counter, which that settlement kept as a
    /// `rejected` revision, leave the order unsent.
    pub fn respelled(&mut self, refused: Vec<(String, i64)>) {
        let mut by: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (name, counter) in refused {
            by.entry(name).or_default().insert(counter);
        }
        for (name, counters) in by {
            mark(&mut self.dirty, &name);
            self.unsent(&name, &counters);
        }
    }

    /// The markers of this writer's records refuse each record they name, pending or, before its
    /// push's answer landed, once that answer does (docs/spec/fields/log.yaml, Flipped).
    fn marked(&mut self, fields: &mut Fields, markers: &[Marker], ts: u64) -> Out<Vec<Settled>> {
        let mut settled = Vec::new();
        for marker in markers {
            if marker.writer != self.writer && !self.retired.contains(&marker.writer) {
                continue;
            }
            mark(&mut self.dirty, &marker.field);
            let Some(holding) = self.fields.get_mut(&marker.field) else {
                continue;
            };
            for (counter, code) in &marker.flipped {
                let dot = Dot::own(*counter);
                let judged = holding
                    .pending
                    .get(&dot)
                    .is_some_and(|pending| pending.writer == marker.writer && pending.judged(ts));
                if judged {
                    holding.pending.remove(&dot);
                    settled.extend(refused(fields, &marker.field, *counter, *code)?);
                } else if marker.writer == self.writer
                    && !holding.pending.contains_key(&dot)
                    && field(fields, &marker.field)?.record(*counter).is_some()
                {
                    holding.flips.insert(*counter, (*code, marker.id));
                }
            }
            if !self.flipping(marker.id) {
                self.revised.insert(marker.id);
            }
        }
        Ok(settled)
    }

    /// docs/spec/fields/log.yaml, Flipped: the refusal a marker held for `name`'s record
    /// `counter` until its answer, now answered or gone unanswered (its re-key refused it, a
    /// rotation released it); the marker is revised once no record it names waits on an answer.
    fn flip(&mut self, name: &str, counter: i64) -> Option<Code> {
        let (code, id) = self.fields.get_mut(name)?.flips.remove(&counter)?;
        if !self.flipping(id) {
            self.revised.insert(id);
        }
        Some(code)
    }

    /// Whether a record the marker `id` refused still waits on its push's answer.
    fn flipping(&self, id: u64) -> bool {
        self.fields
            .values()
            .any(|holding| holding.flips.values().any(|(_, marker)| *marker == id))
    }

    fn holding(&mut self, name: &str) -> Out<&mut Hold> {
        mark(&mut self.dirty, name);
        self.fields.get_mut(name).ok_or_else(|| broken("field"))
    }

    /// A transition of the session: every result valid at one version. Markers refuse first,
    /// the status queries show what is folded, then the chunk answers land (a folded record's
    /// chars the answer lacks leave with the head's), the page's pairs are read, and a folded
    /// record's overlay drops once the chunks are at its transition.
    pub fn transition(&mut self, fields: &mut Fields, transition: Transition) -> Out<Vec<Settled>> {
        self.seen += 1;
        let at = self.seen;
        let ts = transition.ts;
        let touched = Self::touched(&transition);
        let mut settled = self.marked(fields, &transition.markers, ts)?;
        for (writer, name, status, admission) in &transition.status {
            mark(&mut self.dirty, name);
            self.admit(fields, name, *writer, *admission);
            let chunked = transition.chunks.iter().any(|(chunked, _)| chunked == name);
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            if holding.rooms.unnamed.contains(writer)
                && let Some(index) = admission.index
            {
                field(fields, name)?.index(storage::held::ROOMED, *writer, index)?;
                holding.rooms.unnamed.remove(writer);
            }
            if holding.naming.contains(writer) {
                let held = field(fields, name)?;
                match admission.index {
                    Some(index) => held.named_as(*writer, index)?,
                    None => held.unlisted(*writer),
                }
                let unnamed: BTreeSet<Writer> = held.owners().unnamed_writers().collect();
                holding.naming.retain(|writer| unnamed.contains(writer));
            }
            if chunked || holding.deferred.is_some() {
                holding.statused.push((*writer, *status, *admission));
                continue;
            }
            placed_status(
                holding,
                field(fields, name)?,
                (*writer, status.as_ref(), *admission),
                (at, ts),
            )?;
        }
        for (name, page) in &transition.pages {
            mark(&mut self.dirty, name);
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            if holding.page != Some(*page) {
                holding.paged = at;
            }
            holding.page = Some(*page);
        }
        for (name, digest, value) in transition.rows {
            let Some(holding) = self.fields.get_mut(&name) else {
                continue;
            };
            let origin = field(fields, &name)?.origin();
            holding.row = origin
                .filter(|origin| *origin != digest)
                .map(|_| (digest, value, None));
        }
        for name in &transition.refused {
            mark(&mut self.dirty, name);
            if let Some(holding) = self.fields.get_mut(name) {
                holding.refused = true;
            }
        }
        settled.extend(self.release(fields)?);
        for (name, chunks) in transition.chunks {
            mark(&mut self.dirty, &name);
            if self.fields.contains_key(&name) {
                settled.extend(self.arrive(fields, (&name, chunks), (ts, at))?);
            }
        }
        for name in &transition.current {
            if let Some(holding) = self.fields.get_mut(name)
                && holding.answered.is_some()
                && holding.deferred.is_none()
                && !holding.ask
                && holding.chunked != at
            {
                holding.chunked = at;
                holding.fresh = holding.fresh.max(ts);
                mark(&mut self.dirty, name);
            }
        }
        for name in &touched {
            let Some(holding) = self.fields.get_mut(name) else {
                continue;
            };
            rebirth(holding, field(fields, name)?, name)?;
            let pending = holding.pending.len();
            settled.extend(forget_folded(name, holding, field(fields, name)?)?);
            if holding.pending.len() != pending {
                mark(&mut self.dirty, name);
            }
        }
        Ok(settled)
    }

    /// The subscriptions this state holds open: a field's chunks until its first answer, then
    /// while its page's pair is not its answer's, a record of its writer is pending (the answer
    /// carries that writer's status), a folded record waits on an answer past its fold, or a
    /// refusal asked; a retired writer's status, by field, while it has pending records of that
    /// writer; the markers of its
    /// writer once it holds a field, for only a held record of that writer is ever marked, and
    /// of each writer it has pending records of.
    #[must_use]
    pub fn wanted(&self) -> Wanted {
        let mut wanted = Wanted::default();
        let mut writers = BTreeSet::new();
        if self.occupied() {
            writers.insert(self.writer);
        }
        for name in self.fields.keys() {
            let wants = self.wants(name);
            if let Some(version) = wants.chunks {
                wanted.chunks.push((name.clone(), version));
            }
            for (writer, record) in wants.status {
                writers.insert(writer);
                wanted.status.push((writer, name.clone(), record));
            }
        }
        wanted.markers = writers.into_iter().collect();
        wanted
    }

    /// What the field `name` asks for, by the same rule as [`Self::wanted`]; nothing for a field
    /// this writer does not hold.
    #[must_use]
    pub fn wants(&self, name: &str) -> Wants {
        let Some(holding) = self.fields.get(name) else {
            return Wants::default();
        };
        let behind = holding.answered.is_some() && !Self::agrees(holding);
        let first = holding.answered.is_none();
        let waits = holding
            .pending
            .values()
            .any(|pending| pending.folded.is_some() || pending.writer == self.writer)
            || holding.rooms.telling();
        let chunks = (behind || first || waits || holding.ask || self.gated.contains(name))
            .then(|| holding.answered.and_then(|(control, _)| control));
        let mut status: BTreeMap<Writer, Option<u64>> = BTreeMap::new();
        for (dot, pending) in &holding.pending {
            if pending.writer == self.writer {
                continue;
            }
            let record = status.entry(pending.writer).or_default();
            if dot.owned().is_none() && pending.folded.is_none() {
                *record = Some(record.map_or(pending.record, |at| at.min(pending.record)));
            }
        }
        for writer in holding.naming.iter().chain(&holding.rooms.unnamed) {
            let record = status.entry(*writer).or_default();
            *record = Some(record.unwrap_or(0));
        }
        Wants { chunks, status }
    }

    /// docs/spec/fields/sequencer.yaml, Lag: whether the field holds an own record the deployment
    /// answered and no settle has folded into its row, short of a field whose chunk read the
    /// deployment refused, which no answer of a fold reaches, and of a record answered retracted,
    /// which waits on its rows' release, never on a fold.
    #[must_use]
    pub fn lags(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            !holding.refused
                && holding
                    .pending
                    .iter()
                    .any(|(dot, pending)| dot.owned().is_some() && !pending.retracted)
        })
    }

    /// docs/spec/sync/status.yaml, Idle: whether a page answer moved the field's row past the
    /// chunk answer it holds, in a transition after that answer landed, so its chunks are owed
    /// and its head trails the row it shows until they land (docs/spec/fields/base.yaml,
    /// Trailed), short of a field whose chunk read the deployment refused, which no answer
    /// reaches. An answer newer than the page owes the page, not the chunks. `paged` and `chunked`
    /// count arrivals, the transition or answer each landed in, not the deployment's versions: a
    /// push's answer can land its commit's chunks before a transition read ahead of that commit
    /// moves the page, which then reads past them though they are the newer, and trails until the
    /// next transition, whose chunk read still current, or whose newer chunks, move `chunked` past
    /// it.
    #[must_use]
    pub fn trails(&self, name: &str) -> bool {
        self.fields.get(name).is_some_and(|holding| {
            !holding.refused
                && holding.answered.is_some()
                && !Self::agrees(holding)
                && holding.paged > holding.chunked
        })
    }

    /// docs/spec/fields/sequencer.yaml, Lag: the fields whose held state moved since this last
    /// answered, each to be counted again by [`Self::lag`]; every field, the count emptied, when
    /// any may have. A tick so counts only what moved, never every lagging field.
    pub fn lag_moved(&mut self) -> Vec<String> {
        if let (Some(mut moved), Some(dirty)) = (self.moved.replace(BTreeSet::new()), &self.dirty) {
            moved.extend(dirty.iter().cloned());
            return moved.into_iter().collect();
        }
        self.lagged.clear();
        self.fields.keys().cloned().collect()
    }

    /// docs/spec/fields/sequencer.yaml, Lag: the fields `names` whose row a commit deleted, each
    /// counted lagging counted again.
    pub fn fell(&mut self, names: Vec<String>) {
        let Some(moved) = self.moved.as_mut() else {
            return;
        };
        for name in names {
            if self.lagged.contains(&name) {
                moved.insert(name);
            }
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag: whether the field `name` counts lagging.
    pub fn lag(&mut self, name: &str, lagging: bool) {
        if lagging {
            if !self.lagged.contains(name) {
                self.lagged.insert(name.to_owned());
            }
        } else {
            self.lagged.remove(name);
        }
    }

    /// docs/spec/fields/sequencer.yaml, Lag: how many fields count lagging.
    #[must_use]
    pub fn lagging(&self) -> usize {
        self.lagged.len()
    }

    /// docs/spec/sync/hosted.yaml, Resolved: whether a field counted lagging trails the row its
    /// page showed, its chunks owed (docs/spec/fields/base.yaml, Trailed).
    #[must_use]
    pub fn trailing(&self) -> bool {
        self.lagged.iter().any(|name| self.trails(name))
    }

    /// Whether this writer holds any field, whose markers it then reads.
    #[must_use]
    pub fn occupied(&self) -> bool {
        !self.fields.is_empty()
    }

    /// The fields whose wants may have moved since this last answered, none when any may have.
    pub fn changed(&mut self) -> Option<Vec<String>> {
        let dirty = self.dirty.replace(BTreeSet::new());
        match (&mut self.moved, &dirty) {
            (Some(moved), Some(dirty)) => moved.extend(dirty.iter().cloned()),
            _ => self.moved = None,
        }
        dirty.map(|dirty| dirty.into_iter().collect())
    }

    /// Rotation (C8, sync/reclaim.yaml, Rotate): the store moved every held field its queued
    /// records write to the fresh writer in the rotation's own transaction, each minted row the
    /// deployment never logged going back to its anchors (C6), `released`; the state takes the
    /// writer over with it, so no call goes under the fresh writer while a field holds its record
    /// under the retired one. The records already answered stay the retired writer's in each field
    /// (docs/spec/sync/reclaim.yaml, Owners), so the rotation waits on nothing.
    pub fn rotate(&mut self, fresh: Writer, released: Vec<(String, i64)>) {
        for (name, counter) in released {
            self.flip(&name, counter);
        }
        self.parts.clear();
        self.retired.push(self.writer);
        self.writer = fresh;
        self.dirty = None;
    }
}

/// The records `counters` of `field` go on the wire: their rows as minted.
fn send_some(field: &mut Field, counters: &BTreeSet<i64>) -> Vec<(i64, Vec<Edited>)> {
    let mut out = Vec::new();
    for counter in counters {
        if field
            .record(*counter)
            .is_some_and(|record| record.stage.phase() == Phase::Minted)
            && let Some(rows) = field.rows(*counter)
        {
            field.sent(*counter);
            out.push((*counter, rows));
        }
    }
    out
}

/// A chunk answer lands on the field: an unstarted field stands at its seed; a started one whose
/// head is still this device's own seed keys its unsent records again on the answer, through one
/// map from the seed to the log, its items paired by exact identity where the answer names another
/// value than the seed's as the one the field was born from (docs/spec/fields/log.yaml,
/// Unlanded); a started one
/// takes the writer's index when the answer names it first, re-keys what the maps moved, then
/// moves each answered chunk to the answer's: a head cell whose key the answer no longer holds
/// leaves the head, and a key the answer holds that the view's head lacks is placed. One the
/// deployment holds raw keeps its head and shows the row's value the answer carries in place of
/// its chunks, until an answer of its kind lands (docs/spec/fields/log.yaml, Raw), keeping the
/// control version its head stood at, for the answer lands none of its chunks. An answer
/// landing as any writer's (`current` none) takes no index (docs/spec/sync/reclaim.yaml, Ahead).
fn land(
    holding: &mut Hold,
    field: &mut Field,
    chunks: Chunks,
    current: Option<Writer>,
) -> Out<Vec<Unkeyed>> {
    let mut unkeyed = Vec::new();
    match chunks {
        Chunks::Unstarted { page, .. } => {
            holding.answered = Some((None, page));
        }
        Chunks::Started {
            control,
            seed,
            page,
            writer,
            own,
            landing,
            ..
        } => {
            let foreign = field.foreign(seed);
            let asked = own.filter(|_| Some(writer) == current);
            let retired = field
                .owners()
                .retired
                .iter()
                .any(|retired| retired.writer == writer);
            if let (Some(index), true) = (asked, retired) {
                field.named_as(writer, index)?;
            }
            let own = asked.filter(|_| !retired).or_else(|| field.own());
            let raw = match landing {
                Delivery::Chunks { raw: Some(raw), .. } => Some(raw),
                Delivery::Chunks {
                    containers,
                    docs,
                    maps,
                    raw: None,
                } => {
                    unkeyed = match field {
                        Field::Text(chars) => {
                            land_text(chars, own, (containers, &docs), maps, foreign)?;
                            Vec::new()
                        }
                        Field::Kinds(held) => {
                            land_containers(held, own, (containers, docs), maps, (seed, foreign))?
                        }
                    };
                    None
                }
                Delivery::Folds(folds) => {
                    for kept in folds {
                        unkeyed.extend(follow(field, own, &kept, (seed, foreign))?);
                    }
                    None
                }
            };
            if retired {
                field.whole();
            }
            let head = if raw.is_none() {
                Some(control)
            } else {
                holding.answered.and_then(|(control, _)| control)
            };
            field.raw_as(raw);
            field.started();
            holding.answered = Some((head, page));
        }
    }
    Ok(unkeyed)
}

/// docs/spec/fields/log.yaml, Unlanded: the last chunk answer says the field is unstarted and
/// names the digest of another value than the one its head was seeded from, a plain write having
/// moved the row since, a page answer named that value, and the field holds no record: the head
/// becomes that value's seed, the deployment's first state (fields/merge.yaml, Born), so a later
/// write is keyed on it. A record keyed on the old seed goes on it, carrying its digest, and the
/// push runs it at head with its ops dropped, never applied to a value they were not keyed on: a
/// seed's keys and ids are its value's positions, so two seeds of different values name different
/// chars and items alike.
fn rebirth(holding: &mut Hold, field: &mut Field, name: &str) -> Out<()> {
    let (Some((None, answered)), Some(origin)) = (holding.answered, field.origin()) else {
        return Ok(());
    };
    if origin == answered.digest {
        holding.row = None;
        return Ok(());
    }
    if field.pending() {
        return Ok(());
    }
    let Some((digest, value, bare)) = holding
        .row
        .take_if(|(digest, _, _)| *digest == answered.digest)
    else {
        return Ok(());
    };
    let own = field.own();
    match field {
        Field::Text(chars) => {
            let (Value::String(text), None) = (&value, &chars.raw) else {
                return Ok(());
            };
            seed_text(chars, own, text, digest)?;
        }
        Field::Kinds(containers) => containers.rebirth(&value, name, (own, bare))?,
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Unlanded: a push's answer that a field it held stands unstarted, the
/// field bare (docs/spec/fields/log.yaml, Born): the row holds what the call's records left and the
/// field keeps no document, so no status will show them folded. Each own record that push judged
/// folds into the head here, save one answered retracted, which leaves at [`Held::retract`]
/// (docs/spec/fields/log.yaml, Prepared). Where the answer names the digest of the view as the last of them
/// left it, the head's render now with this writer's items under the index `own` the answer names
/// (the one the deployment's judge gave it, which the row's `_id`s name), the head becomes that
/// value's seed, the deployment's first state: at once over the records written since, each keyed
/// again onto it by item id, so their push applies on the row rather than running at head; through
/// [`rebirth`] once none is left. Another digest, a record replaced, leaves the head to the row's
/// page; where it is the digest the head was seeded from, the records leave the head unfolded, so
/// the head is that seed, the deployment's first state. Answers the records the re-key refused.
fn bare(
    holding: &mut Hold,
    field: &mut Field,
    name: &str,
    (writer, ts): (Writer, u64),
    (digest, bare): (u128, Option<u32>),
) -> Out<(Vec<Settled>, Vec<Unkeyed>)> {
    let done: Vec<Dot> = holding
        .pending
        .iter()
        .filter(|(_, pending)| {
            pending.writer == writer
                && pending.folded.is_none()
                && !pending.retracted
                && pending.judged(ts)
        })
        .map(|(dot, _)| *dot)
        .collect();
    let last = done.iter().filter_map(|dot| dot.owned()).max();
    let bare = match (&*field, bare.zip(last)) {
        (Field::Kinds(containers), Some((index, last))) => Some((containers.held_of(last), index)),
        _ => None,
    };
    let left = match last.map(|counter| field.image(counter)).transpose()? {
        Some(mut left) => {
            if let (Field::Kinds(containers), Some(bare)) = (&*field, bare) {
                containers.spell(&mut left, bare);
            }
            let mut hasher = value::Hasher::new(value::Domain::PLAIN);
            hasher.value(&left);
            let first = hasher.finish().first_chunk().copied().unwrap_or_default();
            Some((u128::from_be_bytes(first), left))
        }
        None => None,
    };
    let seeded = left
        .as_ref()
        .is_some_and(|(rendered, _)| *rendered != digest && field.origin() == Some(digest));
    let mut settled = Vec::with_capacity(done.len());
    let mut refused = Vec::new();
    for dot in done {
        holding.pending.remove(&dot);
        if let Some(counter) = dot.owned() {
            if seeded {
                refused.push(counter);
            } else {
                field.fold(counter)?;
            }
            settled.push(Settled::Folded {
                field: name.to_owned(),
                counter,
            });
        }
    }
    field.refuse(&refused)?;
    let Some((rendered, left)) = left else {
        return Ok((settled, Vec::new()));
    };
    if rendered != digest || field.origin() == Some(digest) {
        return Ok((settled, Vec::new()));
    }
    if !field.pending() {
        holding.row = Some((digest, left, bare));
        return Ok((settled, Vec::new()));
    }
    let own = field.own();
    let unkeyed = match field {
        Field::Text(chars) => {
            let (Value::String(text), None) = (&left, &chars.raw) else {
                return Ok((settled, Vec::new()));
            };
            seed_text(chars, own, text, digest)?;
            Vec::new()
        }
        Field::Kinds(containers) => containers.reborn(&left, name, (own, bare))?,
    };
    Ok((settled, unkeyed))
}

/// docs/spec/fields/log.yaml, Follow: a kept fold lands as the chunks it wrote, the device's own
/// fold of its records over the head writing them.
fn follow(
    field: &mut Field,
    own: Option<u32>,
    kept: &Kept,
    (seed, foreign): (u128, bool),
) -> Out<Vec<Unkeyed>> {
    let mut next = kept.next;
    let records = &kept.followed.records;
    let unkeyed = match field {
        Field::Text(chars) => {
            let (router, chunks, maps) = chars.replay(records, (&mut next, kept.counter))?;
            if foreign {
                chars.realign(&router, &chunks)?;
            }
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            lay_text(chars, own, router, &chunks, maps)?;
            Vec::new()
        }
        Field::Kinds(containers) => {
            let heads =
                containers.replay(records, &kept.followed.fronts, (&mut next, kept.counter))?;
            if next != kept.next {
                return Err(broken("a followed fold that numbered a document"));
            }
            if containers.seeded()
                || containers
                    .origin
                    .is_some_and(|origin| origin.digest != seed)
            {
                containers.reseed(heads, own, foreign)?
            } else {
                containers.jump(heads, own)?;
                Vec::new()
            }
        }
    };
    Ok(unkeyed)
}

/// Lands a chunk answer read at `ts` in the transition or answer `at`: the device's records its
/// status shows folded leave pending with it. An answer read before one already landed lands
/// nothing, for a push's answer can land its commit's chunks ahead of a transition read before it.
fn landing(
    holding: &mut Hold,
    field: &mut Field,
    chunks: Chunks,
    current: Option<Writer>,
    (ts, at): (u64, u64),
) -> Out<Vec<Unkeyed>> {
    if holding.landed.is_some_and(|(_, landed, _)| ts < landed) {
        return Ok(Vec::new());
    }
    let read = match &chunks {
        Chunks::Started { writer, status, .. } => Some((*writer, *status)),
        Chunks::Unstarted { .. } => None,
    };
    if let Chunks::Started { members, .. } = &chunks {
        for named in members {
            let writers: BTreeSet<Writer> = holding
                .pending
                .values()
                .map(|pending| pending.writer)
                .filter(|writer| Hex::encode(&writer.0) == named.writer)
                .collect();
            for writer in writers {
                placed_status(
                    holding,
                    field,
                    (writer, named.status.as_ref(), named.admission),
                    (at, ts),
                )?;
            }
        }
    }
    let unkeyed = land(holding, field, chunks, current)?;
    holding.ask = false;
    holding.refused = false;
    holding.chunked = at;
    holding.fresh = holding.fresh.max(ts);
    if let Some((writer, status)) = read {
        holding.landed = Some((writer, ts, status));
        for (dot, pending) in &mut holding.pending {
            if pending.writer == writer
                && pending.folded.is_none()
                && pending.judged(ts)
                && folds(status.as_ref(), dot.counter)
            {
                pending.folded = Some(at);
            }
        }
    }
    Ok(unkeyed)
}

/// docs/spec/sync/peers.yaml, Released: the status reads held while the field's chunks waited,
/// taken up as those chunks land.
fn statused(holding: &mut Hold, held: &mut Field, (at, ts): (u64, u64)) -> Out<()> {
    for (writer, status, admission) in std::mem::take(&mut holding.statused) {
        placed_status(
            holding,
            held,
            (writer, status.as_ref(), admission),
            (at, ts),
        )?;
    }
    Ok(())
}

/// A status of `writer` answered `admission`: its placed records enter the view under its index,
/// and those it shows folded are marked folded at `at`.
fn placed_status(
    holding: &mut Hold,
    held: &mut Field,
    (writer, status, admission): (Writer, Option<&Status>, Admission),
    (at, ts): (u64, u64),
) -> Out<()> {
    if let Some(next) = admission.next {
        holding.succeed(writer, next);
        placed_status(
            holding,
            held,
            (
                next.writer,
                next.status.as_ref(),
                Admission {
                    ready: next.ready,
                    index: next.index,
                    next: None,
                    sealed: false,
                },
            ),
            (at, ts),
        )?;
    }
    if let Some(index) = admission.index
        && held
            .owners()
            .retired
            .iter()
            .any(|retired| retired.writer == writer)
    {
        held.named_as(writer, index)?;
    }
    holding.placed(held, writer, admission)?;
    for (dot, pending) in &mut holding.pending {
        if pending.writer != writer || pending.folded.is_some() {
            continue;
        }
        let folded = if pending.ts.is_none() {
            let decided = admission.ready.is_some_and(|ready| ready >= pending.record);
            placed_folds(status, decided, dot.counter)
        } else {
            pending.judged(ts) && folds(status, dot.counter)
        };
        if folded {
            pending.folded = Some(at);
        }
    }
    Ok(())
}

/// Whether a status shows `counter` folded: none left unfolded, or the counter before the
/// first unfolded one or within what a narrowed fold folded.
fn folds(status: Option<&Status>, counter: i64) -> bool {
    status.is_none_or(|status| {
        counter < status.counter || status.through.is_some_and(|through| counter <= through)
    })
}

/// Forgets every pending record of the field folded into chunks that have landed.
fn forget_folded(name: &str, holding: &mut Hold, held: &mut Field) -> Out<Vec<Settled>> {
    let done: Vec<Dot> = holding
        .pending
        .iter()
        .filter(|(_, pending)| {
            !pending.retracted
                && pending
                    .folded
                    .is_some_and(|folded| folded <= holding.chunked)
        })
        .map(|(dot, _)| *dot)
        .collect();
    let own: Vec<i64> = done.iter().filter_map(|dot| dot.owned()).collect();
    if let Some(chars) = held.chars_mut().filter(|_| !own.is_empty()) {
        chars.unlanded(&own)?;
        unhead_unfolded(chars, &own)?;
    }
    let mut settled = Vec::with_capacity(own.len());
    for dot in done {
        holding.pending.remove(&dot);
        held.forget(dot)?;
        if let Some(counter) = dot.owned() {
            settled.push(Settled::Folded {
                field: name.to_owned(),
                counter,
            });
        }
    }
    forget_left(holding, held)?;
    Ok(settled)
}

/// docs/spec/sync/peers.yaml, Ranked, Released: each room record its room decided leaves once the
/// field's chunks read at or past the decision landed, or at once where the deployment refused
/// them, so the view never shows neither the record nor chunks holding it.
fn forget_left(holding: &mut Hold, held: &mut Field) -> Out<()> {
    for dot in holding.rooms.leaving(holding.fresh, holding.refused) {
        held.forget(dot)?;
    }
    Ok(())
}

/// A text's answer: one container, its chunks; one `foreign`, born from another value than the
/// seed's, lands on the seed's alignment to it ([`Chars::realign`]).
fn land_text(
    field: &mut Chars,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, &[(u32, Vec<u8>)]),
    maps: Vec<Map>,
    foreign: bool,
) -> Out<()> {
    let [root] =
        <[Shape; 1]>::try_from(containers).map_err(|_| broken("a text answered as containers"))?;
    let mut chunks = Vec::with_capacity(docs.len());
    for (inc, bytes) in docs {
        chunks.push(Chunk::decode(bytes, *inc).map_err(|_| broken("a chunk"))?);
    }
    if foreign {
        field.realign(&root.router, &chunks)?;
    }
    lay_text(field, own, root.router, &chunks, maps)
}

/// docs/spec/fields/log.yaml, Born: a text's head becomes the seed of `text`, the row's value of
/// digest `digest`, the deployment's first state. Its head holds keys no incarnation of that
/// seed's router ranks (its own folded records' and its old seed's), which [`lay_text`] walks
/// past, so it aligns them onto the seed first ([`Chars::realign`]): each char the alignment
/// keeps takes the seed's key, and a folded record's char is never shown beside its seed's.
fn seed_text(field: &mut Chars, own: Option<u32>, text: &str, digest: u128) -> Out<()> {
    let (router, chunks, maps) = Chars::first(text, &storage::held::BOUND)?;
    field.realign(&router, &chunks)?;
    lay_text(field, own, router, &chunks, maps)?;
    field.origin = Some(digest);
    Ok(())
}

/// A text's head moved to `chunks` under `router`, the maps `maps` joined: each answered chunk
/// becomes the answer's ([`land_text`]).
fn lay_text(
    field: &mut Chars,
    own: Option<u32>,
    router: Router,
    chunks: &[Chunk],
    maps: Vec<Map>,
) -> Out<()> {
    {
        {
            field.name_ties(chunks)?;
            field.apply(&[], maps, router.clone(), own)?;
            let mut ops = Vec::new();
            for chunk in chunks {
                let mut had: Vec<(Run, i64)> = Vec::new();
                let mut shows: HashMap<(Run, i64), char> = HashMap::new();
                for (handle, run, off, len) in field.view.of(chunk.inc)? {
                    let text = field.view.text(handle, len);
                    for (k, c) in (0..len).zip(text.chars()) {
                        let (piece, _) = field.view.piece(handle + k)?;
                        if piece.state() == State::Head {
                            let key = (Run::clone(&run), off + i64::from(k));
                            shows.insert(key.clone(), c);
                            had.push(key);
                        }
                    }
                }
                let mut keys: HashSet<(Run, i64)> = HashSet::new();
                let mut inserts = Vec::new();
                for seg in &chunk.text.segs {
                    for (k, c) in seg.text.chars().enumerate() {
                        let off = seg.off + i64::try_from(k).map_err(|_| broken("offset"))?;
                        let key = (Run::clone(&seg.run), off);
                        // A gap's key is one a landing deleted that the chunks' fold predates:
                        // placing it as head would keep its hide and its removals. A head cell
                        // showing another char holds a seed key the deployment's start seeded
                        // from another value: it takes the answer's char.
                        let stands = match field.view.held(&seg.run, off)? {
                            Some(keyed) if keyed.state == State::Head => {
                                shows.get(&key) == Some(&c)
                            }
                            Some(keyed) => keyed.state != State::Own,
                            None => false,
                        };
                        keys.insert(key);
                        if !stands {
                            inserts.push((Run::clone(&seg.run), off, c));
                        }
                    }
                }
                let deletes = cut(had.into_iter().filter(|key| !keys.contains(key)));
                if !deletes.is_empty() {
                    ops.push(Op::Delete { spans: deletes });
                }
                for (run, off, c) in inserts {
                    ops.push(Op::Insert {
                        spans: vec![Span { run, off, len: 1 }],
                        text: c.to_string(),
                    });
                }
            }
            if !ops.is_empty() {
                let index = own.unwrap_or(0);
                field.apply(&[(index, None, ops.as_slice())], Vec::new(), router, own)?;
            }
        }
    }
    Ok(())
}

/// The spans a landing deletes `cells` by: the cells that follow one another in a run as one.
#[must_use]
pub fn cut(cells: impl IntoIterator<Item = (Run, i64)>) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (run, off) in cells {
        match spans.last_mut() {
            Some(last)
                if last.run == run
                    && last.off + i64::try_from(last.len).unwrap_or(i64::MAX) == off =>
            {
                last.len += 1;
            }
            _ => spans.push(Span { run, off, len: 1 }),
        }
    }
    spans
}

/// Any other kind's answer lands as a clean jump: each container's router and shelves the
/// answer's, each document it carries placed in the container that names it, each map in the
/// container whose head held its incarnation; on a seed no answer confirmed, or one of another
/// value than the log was born from (`seed`, a bare push's handler having moved the row since an
/// answer confirmed it), its records keyed again through one map from the seed to the log, by
/// exact identity where the answer is `foreign` ([`Containers::reseed`]).
fn land_containers(
    field: &mut Containers,
    own: Option<u32>,
    (containers, docs): (Vec<Shape>, Vec<(u32, Vec<u8>)>),
    maps: Vec<Map>,
    (seed, foreign): (u128, bool),
) -> Out<Vec<Unkeyed>> {
    let mut heads: Vec<(Vec<String>, Content, Head)> = Vec::with_capacity(containers.len());
    for shape in containers {
        let Some(at) = field
            .addresses
            .iter()
            .position(|address| *address == shape.address)
        else {
            continue;
        };
        let content = *field
            .contents
            .get(at)
            .ok_or_else(|| broken("a container"))?;
        let mut head = Head {
            router: shape.router,
            ..Head::default()
        };
        if let Some(shelves) = &shape.shelves {
            let mut reader = Reader::new(shelves);
            match content {
                Content::List | Content::Tree => {
                    head.index = Index::read(&mut reader).map_err(|_| broken("an index"))?;
                }
                Content::Keyed => {
                    head.directory =
                        Directory::read(&mut reader).map_err(|_| broken("a directory"))?;
                }
                Content::Marks => {
                    head.valued =
                        Valued::read(&mut reader).map_err(|_| broken("a value directory"))?;
                }
                Content::Text => {}
            }
        }
        heads.push((shape.address, content, head));
    }
    let valued: HashMap<Inc, usize> = heads
        .iter()
        .enumerate()
        .flat_map(|(at, (_, _, head))| {
            head.valued
                .shelves
                .iter()
                .map(move |shelf| (shelf.number, at))
        })
        .collect();
    for (number, bytes) in docs {
        let placed = heads
            .iter_mut()
            .enumerate()
            .find_map(|(at, (_, content, head))| {
                if head.router.holds(number) {
                    let chunk = if matches!(content, Content::List | Content::Tree) {
                        Chunk::decode_list(&bytes, number)
                    } else {
                        Chunk::decode(&bytes, number)
                    };
                    return Some(chunk.map(|chunk| head.chunks.push(chunk)));
                }
                if head.index.get(number).is_some() {
                    return Some(Ids::decode(&bytes, number).map(|ids| head.ids.push(ids)));
                }
                if head.directory.get(number).is_some() {
                    return Some(Slots::decode(&bytes, number).map(|slots| head.slots.push(slots)));
                }
                if valued.get(&number) == Some(&at) {
                    return Some(
                        Values::decode(&bytes, number).map(|values| head.values.push(values)),
                    );
                }
                None
            });
        placed
            .ok_or_else(|| broken("a document no container names"))?
            .map_err(|_| broken("a document"))?;
    }
    place(field, &mut heads, maps)?;
    let heads = heads
        .into_iter()
        .map(|(address, _, head)| (address, head))
        .collect();
    if field.seeded() || field.origin.is_some_and(|origin| origin.digest != seed) {
        return Ok(field.reseed(heads, own, foreign)?);
    }
    field.jump(heads, own)?;
    Ok(Vec::new())
}

/// docs/spec/fields/log.yaml, Repointed: each of the answer's maps joins the head of the
/// container the incarnation it retired stands in ([`owner`]); one no chain brings to a router
/// refuses the answer.
fn place(
    field: &Containers,
    heads: &mut [(Vec<String>, Content, Head)],
    maps: Vec<Map>,
) -> Out<()> {
    if maps.is_empty() {
        return Ok(());
    }
    let mut owners: HashMap<Inc, usize> = HashMap::new();
    for (at, docs) in field.head.iter().enumerate() {
        owners.extend(docs.router.entries().iter().map(|entry| (entry.inc, at)));
    }
    for (address, _, head) in heads.iter() {
        if let Some(at) = field.addresses.iter().position(|held| held == address) {
            for entry in head.router.entries() {
                owners.entry(entry.inc).or_insert(at);
            }
        }
    }
    let placed: Vec<Option<usize>> = {
        let made: HashMap<Inc, &Map> = maps.iter().map(|map| (map.inc, map)).collect();
        maps.iter()
            .map(|map| owner(&mut owners, &made, map.inc))
            .collect()
    };
    for (map, at) in maps.into_iter().zip(placed) {
        let head = at
            .and_then(|at| field.addresses.get(at))
            .and_then(|address| heads.iter_mut().find(|(held, _, _)| held == address))
            .ok_or_else(|| broken("a re-key map no container's router reaches"))?;
        head.2.maps.push(map);
    }
    Ok(())
}

/// docs/spec/fields/log.yaml, Repointed: the container incarnation `inc` stands in, by the
/// routers the device's head and the answer hold, else through the incarnations the map that
/// retired it made, for a chunk made and retired since the device's version stands in no router.
fn owner(owners: &mut HashMap<Inc, usize>, made: &HashMap<Inc, &Map>, inc: Inc) -> Option<usize> {
    if let Some(at) = owners.get(&inc) {
        return Some(*at);
    }
    let map = made.get(&inc)?;
    let at = map.entries.iter().find_map(|entry| {
        (entry.inc != inc)
            .then(|| owner(owners, made, entry.inc))
            .flatten()
    })?;
    owners.insert(inc, at);
    Some(at)
}

/// Records whose fold the chunks are at: a char of theirs the head never held was deleted by
/// that fold, and leaves with it before the records' overlays drop.
fn unhead_unfolded(field: &mut Chars, done: &[i64]) -> Out<()> {
    let mut spans = Vec::new();
    for counter in done {
        let Some(record) = field.records.get(counter) else {
            continue;
        };
        for insert in record.inserts() {
            for k in 0..insert.len {
                let Ok((piece, item)) = field.view.piece(insert.handle + k) else {
                    continue;
                };
                if piece.state() != State::Own {
                    continue;
                }
                if let Some((run, off)) = field.view.key(piece) {
                    spans.push(Span {
                        run: Run::clone(run),
                        off: off + i64::from(item),
                        len: 1,
                    });
                }
            }
        }
    }
    if spans.is_empty() {
        return Ok(());
    }
    let own = field.own.unwrap_or(0);
    let router = field.view.router.clone();
    let ops = [Op::Delete { spans }];
    field.apply(
        &[(own, None, ops.as_slice())],
        Vec::new(),
        router,
        field.own,
    )?;
    Ok(())
}
